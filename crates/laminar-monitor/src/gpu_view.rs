//! Zero-copy D3D11 SwapChain + HLSL shader viewport with checkerboard alpha & HDR16F tone-mapping.

use laminar_d3d11::{device_adapter_name, FrameMetadata};
use laminar_monitor::telemetry::fit_aspect_rect;
use laminar_proto::types::DXGI_FORMAT_R16G16B16A16_FLOAT;
use laminar_proto::ColorSpace;
use std::ffi::c_void;
use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{FALSE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD,
    D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

const HLSL_SRC: &str = r#"
cbuffer PreviewParams : register(b0)
{
    float4 rect_ndc;    // (x0, y0, x1, y1)
    float2 view_size;
    uint   alpha_mode;  // 0=premult, 1=straight, 2=opaque
    uint   flags;       // bit0=checkerboard, bit1=hdr_tonemap
};

Texture2D tex : register(t0);
SamplerState samp : register(s0);

struct VSOut
{
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint vid : SV_VertexID)
{
    VSOut o;
    float2 p;
    if (vid == 0)      p = float2(-1.0, -1.0);
    else if (vid == 1) p = float2(-1.0,  3.0);
    else               p = float2( 3.0, -1.0);
    o.pos = float4(p, 0.0, 1.0);
    o.uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}

float3 reinhard_srgb(float3 c)
{
    float3 mapped = max(c, 0.0) / (1.0 + max(c, 0.0));
    return pow(saturate(mapped), 1.0 / 2.2);
}

float4 ps_main(VSOut i) : SV_TARGET
{
    float2 ndc = float2(i.pos.x / max(view_size.x, 1.0) * 2.0 - 1.0,
                        1.0 - i.pos.y / max(view_size.y, 1.0) * 2.0);
    float3 outer = float3(0.043, 0.059, 0.078); // #0B0F14
    if (ndc.x < rect_ndc.x || ndc.x > rect_ndc.z || ndc.y < rect_ndc.y || ndc.y > rect_ndc.w)
        return float4(outer, 1.0);

    float2 uv;
    uv.x = (ndc.x - rect_ndc.x) / max(rect_ndc.z - rect_ndc.x, 1e-5);
    uv.y = (rect_ndc.w - ndc.y) / max(rect_ndc.w - rect_ndc.y, 1e-5);

    float3 bg = float3(0.035, 0.051, 0.071); // #090D12
    if ((flags & 1u) != 0u)
    {
        float cx = floor(i.pos.x / 16.0);
        float cy = floor(i.pos.y / 16.0);
        float odd = fmod(cx + cy, 2.0);
        bg = lerp(float3(0.078, 0.106, 0.141), float3(0.114, 0.149, 0.200), odd);
    }

    float4 s = tex.Sample(samp, uv);
    float3 rgb = s.rgb;
    float a = saturate(s.a);

    if ((flags & 2u) != 0u)
    {
        // Tone-map linear/HDR float buffers for clean SDR display.
        if (alpha_mode == 0u && a > 1e-4)
            rgb = reinhard_srgb(rgb / a) * a;
        else
            rgb = reinhard_srgb(rgb);
    }

    float3 out_rgb;
    if (alpha_mode == 0u)
        out_rgb = rgb + bg * (1.0 - a);
    else if (alpha_mode == 1u)
        out_rgb = lerp(bg, rgb, a);
    else
        out_rgb = rgb;

    return float4(saturate(out_rgb), 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct PreviewParams {
    rect_ndc: [f32; 4],
    view_size: [f32; 2],
    alpha_mode: u32,
    flags: u32,
}

fn compile_shader(entry: &[u8], target: &[u8]) -> Result<ID3DBlob, String> {
    let mut blob: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            HLSL_SRC.as_ptr().cast::<c_void>(),
            HLSL_SRC.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut blob,
            Some(&mut err),
        )
    };
    if let Err(e) = hr {
        let msg = err
            .map(|b| unsafe {
                let ptr = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
            })
            .unwrap_or_default();
        return Err(format!("D3DCompile failed: {e} {msg}"));
    }
    blob.ok_or_else(|| "D3DCompile returned null blob".to_string())
}

pub struct GpuView {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    cached_tex_ptr: usize,
    cached_srv: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
    adapter_name: String,
}

impl GpuView {
    pub fn new(device: ID3D11Device, hwnd: HWND, width: u32, height: u32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        let context = unsafe {
            device
                .GetImmediateContext()
                .map_err(|e| format!("GetImmediateContext failed: {e}"))?
        };
        let adapter_name = device_adapter_name(&device);
        let dxgi_dev: IDXGIDevice = device
            .cast()
            .map_err(|e| format!("cast IDXGIDevice failed: {e}"))?;
        let adapter: IDXGIAdapter = unsafe {
            dxgi_dev
                .GetAdapter()
                .map_err(|e| format!("GetAdapter failed: {e}"))?
        };
        let factory: IDXGIFactory2 = unsafe {
            adapter
                .GetParent()
                .map_err(|e| format!("GetParent(IDXGIFactory2) failed: {e}"))?
        };

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: FALSE,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swap_chain = unsafe {
            factory
                .CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)
                .map_err(|e| format!("CreateSwapChainForHwnd failed: {e}"))?
        };

        let vs_blob = compile_shader(b"vs_main\0", b"vs_4_0\0")?;
        let ps_blob = compile_shader(b"ps_main\0", b"ps_4_0\0")?;

        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        unsafe {
            let vs_bytes = std::slice::from_raw_parts(
                vs_blob.GetBufferPointer() as *const u8,
                vs_blob.GetBufferSize(),
            );
            let ps_bytes = std::slice::from_raw_parts(
                ps_blob.GetBufferPointer() as *const u8,
                ps_blob.GetBufferSize(),
            );
            device
                .CreateVertexShader(vs_bytes, None, Some(&mut vs))
                .map_err(|e| format!("CreateVertexShader failed: {e}"))?;
            device
                .CreatePixelShader(ps_bytes, None, Some(&mut ps))
                .map_err(|e| format!("CreatePixelShader failed: {e}"))?;
        }

        let samp_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let mut sampler: Option<ID3D11SamplerState> = None;
        unsafe {
            device
                .CreateSamplerState(&samp_desc, Some(&mut sampler))
                .map_err(|e| format!("CreateSamplerState failed: {e}"))?;
        }

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<PreviewParams>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cbuffer: Option<ID3D11Buffer> = None;
        unsafe {
            device
                .CreateBuffer(&cb_desc, None, Some(&mut cbuffer))
                .map_err(|e| format!("CreateBuffer(cbuffer) failed: {e}"))?;
        }

        let mut view = Self {
            device,
            context,
            swap_chain,
            rtv: None,
            vs: vs.ok_or("missing vertex shader")?,
            ps: ps.ok_or("missing pixel shader")?,
            sampler: sampler.ok_or("missing sampler state")?,
            cbuffer: cbuffer.ok_or("missing constant buffer")?,
            cached_tex_ptr: 0,
            cached_srv: None,
            width: w,
            height: h,
            adapter_name,
        };
        view.recreate_rtv()?;
        Ok(view)
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    fn recreate_rtv(&mut self) -> Result<(), String> {
        let backbuf: ID3D11Texture2D = unsafe {
            self.swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain::GetBuffer failed: {e}"))?
        };
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        unsafe {
            self.device
                .CreateRenderTargetView(&backbuf, None, Some(&mut rtv))
                .map_err(|e| format!("CreateRenderTargetView failed: {e}"))?;
        }
        self.rtv = rtv;
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return;
        }
        self.rtv = None;
        unsafe {
            let _ = self.swap_chain.ResizeBuffers(
                2,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            );
        }
        self.width = w;
        self.height = h;
        let _ = self.recreate_rtv();
    }

    pub fn clear_cached_srv(&mut self) {
        self.cached_tex_ptr = 0;
        self.cached_srv = None;
    }

    pub fn render(&mut self, frame: Option<(&ID3D11Texture2D, FrameMetadata)>, checkerboard: bool) {
        let Some(ref rtv) = self.rtv else {
            return;
        };
        let clear = [0.043f32, 0.047, 0.055, 1.0]; // #0B0C0E Smoke ink
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context.ClearRenderTargetView(rtv, &clear);
        }

        if let Some((tex, meta)) = frame {
            let raw_ptr = tex.as_raw() as usize;
            if raw_ptr != self.cached_tex_ptr || self.cached_srv.is_none() {
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                if unsafe {
                    self.device
                        .CreateShaderResourceView(tex, None, Some(&mut srv))
                        .is_ok()
                } {
                    self.cached_srv = srv;
                    self.cached_tex_ptr = raw_ptr;
                } else {
                    self.cached_srv = None;
                    self.cached_tex_ptr = 0;
                }
            }

            if let Some(ref srv) = self.cached_srv {
                let (x0, y0, x1, y1) =
                    fit_aspect_rect(self.width, self.height, meta.width, meta.height);
                let is_hdr = meta.dxgi_format == DXGI_FORMAT_R16G16B16A16_FLOAT
                    || matches!(meta.color_space, ColorSpace::Hdr10Pq | ColorSpace::HdrScRgb);
                let mut flags = 0u32;
                if checkerboard {
                    flags |= 1;
                }
                if is_hdr {
                    flags |= 2;
                }
                let params = PreviewParams {
                    rect_ndc: [x0, y0, x1, y1],
                    view_size: [self.width as f32, self.height as f32],
                    alpha_mode: meta.alpha_mode as u32,
                    flags,
                };
                unsafe {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self
                        .context
                        .Map(
                            &self.cbuffer,
                            0,
                            D3D11_MAP_WRITE_DISCARD,
                            0,
                            Some(&mut mapped),
                        )
                        .is_ok()
                    {
                        std::ptr::copy_nonoverlapping(
                            &params as *const PreviewParams,
                            mapped.pData.cast::<PreviewParams>(),
                            1,
                        );
                        self.context.Unmap(&self.cbuffer, 0);
                    }
                    let vp = D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: self.width as f32,
                        Height: self.height as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    };
                    self.context.RSSetViewports(Some(&[vp]));
                    self.context
                        .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.context.IASetInputLayout(None);
                    self.context.VSSetShader(&self.vs, None);
                    self.context.PSSetShader(&self.ps, None);
                    self.context
                        .PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
                    self.context
                        .PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
                    self.context
                        .PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    self.context.Draw(3, 0);
                    // Unbind SRV so the receiver can freely recycle the texture next frame.
                    self.context.PSSetShaderResources(0, Some(&[None]));
                }
            }
        } else {
            self.cached_tex_ptr = 0;
            self.cached_srv = None;
        }

        unsafe {
            let _ = self.swap_chain.Present(1, DXGI_PRESENT(0));
        }
    }
}
