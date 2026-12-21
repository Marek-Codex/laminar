// Single-file C# / .NET / Unity P/Invoke bindings for Laminar v1.2.1 (laminar.dll).
// Zero external dependencies. Drop directly into a .NET project or Unity Assets/Plugins folder.
//
// Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.

using System;
using System.Runtime.InteropServices;

namespace PlexusForge.Laminar
{
    public enum BroadcastMode : uint
    {
        Dual = 0,
        LaminarOnly = 1,
        Spout2Only = 2,
    }

    public enum AlphaMode : uint
    {
        Premultiplied = 0,
        Straight = 1,
        Opaque = 2,
    }

    public enum ColorSpace : uint
    {
        Srgb = 0,
        LinearSrgb = 1,
        Hdr10Pq = 2,
        HdrScRgb = 3,
    }

    public enum SelectorMode : uint
    {
        Pinned = 0,
        ActiveSpout2 = 1,
        FirstAvailable = 2,
    }

    public enum PollStatus : int
    {
        Disconnected = 0,
        NoNewFrame = 1,
        Updated = 2,
    }

    public static class DxgiFormat
    {
        public const uint R16G16B16A16Float = 10;
        public const uint R16G16B16A16Unorm = 11;
        public const uint R10G10B10A2Unorm = 24;
        public const uint R8G8B8A8Unorm = 28;
        public const uint B8G8R8A8Unorm = 87;
        public const uint B8G8R8X8Unorm = 88;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FrameInfo
    {
        public uint Width;
        public uint Height;
        public uint DxgiFormat;
        public uint AlphaMode;
        public uint ColorSpace;
        public uint Protocol; // 1 = Laminar v1, 2 = Spout2
        public ulong FrameNumber;
        public ulong TimestampNs;
        public int HasAudio;
        public int CrossGpuFallback;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct AudioInfo
    {
        public uint SampleRate;
        public uint Channels;
        public uint Frames;
        public ulong TimestampNs;
    }

    internal static class Native
    {
        private const string Dll = "laminar";

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_version();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern ulong laminar_now_ns();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint laminar_clean_orphans();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_discover_json();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_free_string(IntPtr ptr);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_sender_create_d3d11(
            IntPtr id3d11Device,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string nameUtf8,
            uint broadcastMode,
            uint alphaMode,
            uint colorSpace);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_sender_create_cpu(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string nameUtf8,
            uint broadcastMode,
            uint alphaMode,
            uint colorSpace);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int laminar_sender_submit_d3d11(IntPtr sender, IntPtr id3d11Texture2D, ulong timestampNs);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int laminar_sender_submit_rgba(
            IntPtr sender,
            byte[] rgbaBytes,
            uint width,
            uint height,
            uint strideBytes,
            uint dxgiFormat,
            ulong timestampNs);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int laminar_sender_submit_audio(
            IntPtr sender,
            float[] interleavedF32,
            uint frames,
            uint channels,
            uint sampleRate,
            ulong timestampNs);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_sender_set_alpha_mode(IntPtr sender, uint alphaMode);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_sender_set_color_space(IntPtr sender, uint colorSpace);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_sender_destroy(IntPtr sender);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_receiver_create_d3d11(IntPtr id3d11Device);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr laminar_receiver_create_cpu();

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int laminar_receiver_poll_d3d11(
            IntPtr receiver,
            uint selectorMode,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string pinnedNameUtf8,
            out IntPtr outTexture,
            out FrameInfo outInfo);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int laminar_receiver_poll_rgba(
            IntPtr receiver,
            uint selectorMode,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string pinnedNameUtf8,
            byte[] outBytes,
            UIntPtr outCapacity,
            out FrameInfo outInfo);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern uint laminar_receiver_poll_audio(
            IntPtr receiver,
            float[] outSamples,
            uint maxFrames,
            out AudioInfo outInfo);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_receiver_disconnect(IntPtr receiver);

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void laminar_receiver_destroy(IntPtr receiver);
    }

    public static class LaminarApi
    {
        public static string Version => Marshal.PtrToStringUTF8(Native.laminar_version()) ?? "1.2.1";
        public static ulong NowNs() => Native.laminar_now_ns();
        public static uint CleanOrphans() => Native.laminar_clean_orphans();

        public static string DiscoverJson()
        {
            IntPtr ptr = Native.laminar_discover_json();
            if (ptr == IntPtr.Zero) return "[]";
            try
            {
                return Marshal.PtrToStringUTF8(ptr) ?? "[]";
            }
            finally
            {
                Native.laminar_free_string(ptr);
            }
        }
    }

    public sealed class LaminarSender : IDisposable
    {
        private IntPtr _handle;

        private LaminarSender(IntPtr handle) => _handle = handle;

        public static LaminarSender CreateD3D11(
            IntPtr id3d11Device,
            string name,
            BroadcastMode mode = BroadcastMode.Dual,
            AlphaMode alpha = AlphaMode.Premultiplied,
            ColorSpace colorSpace = ColorSpace.Srgb)
        {
            IntPtr h = Native.laminar_sender_create_d3d11(
                id3d11Device, name, (uint)mode, (uint)alpha, (uint)colorSpace);
            if (h == IntPtr.Zero) throw new InvalidOperationException("Failed to create D3D11 Laminar sender.");
            return new LaminarSender(h);
        }

        public static LaminarSender CreateCpu(
            string name,
            BroadcastMode mode = BroadcastMode.Dual,
            AlphaMode alpha = AlphaMode.Premultiplied,
            ColorSpace colorSpace = ColorSpace.Srgb)
        {
            IntPtr h = Native.laminar_sender_create_cpu(
                name, (uint)mode, (uint)alpha, (uint)colorSpace);
            if (h == IntPtr.Zero) throw new InvalidOperationException("Failed to create CPU Laminar sender.");
            return new LaminarSender(h);
        }

        public bool SubmitD3D11(IntPtr id3d11Texture2D, ulong timestampNs = 0)
        {
            EnsureAlive();
            ulong ts = timestampNs == 0 ? LaminarApi.NowNs() : timestampNs;
            return Native.laminar_sender_submit_d3d11(_handle, id3d11Texture2D, ts) != 0;
        }

        public bool SubmitPixels(
            byte[] pixels,
            uint width,
            uint height,
            uint strideBytes = 0,
            uint dxgiFormat = DxgiFormat.B8G8R8A8Unorm,
            ulong timestampNs = 0)
        {
            EnsureAlive();
            ulong ts = timestampNs == 0 ? LaminarApi.NowNs() : timestampNs;
            return Native.laminar_sender_submit_rgba(_handle, pixels, width, height, strideBytes, dxgiFormat, ts) != 0;
        }

        public bool SubmitAudio(
            float[] interleavedF32,
            uint frames,
            uint channels,
            uint sampleRate = 48000,
            ulong timestampNs = 0)
        {
            EnsureAlive();
            ulong ts = timestampNs == 0 ? LaminarApi.NowNs() : timestampNs;
            return Native.laminar_sender_submit_audio(_handle, interleavedF32, frames, channels, sampleRate, ts) != 0;
        }

        public void SetAlphaMode(AlphaMode mode)
        {
            EnsureAlive();
            Native.laminar_sender_set_alpha_mode(_handle, (uint)mode);
        }

        public void SetColorSpace(ColorSpace cs)
        {
            EnsureAlive();
            Native.laminar_sender_set_color_space(_handle, (uint)cs);
        }

        private void EnsureAlive()
        {
            if (_handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(LaminarSender));
        }

        public void Dispose()
        {
            if (_handle != IntPtr.Zero)
            {
                Native.laminar_sender_destroy(_handle);
                _handle = IntPtr.Zero;
            }
            GC.SuppressFinalize(this);
        }

        ~LaminarSender() => Dispose();
    }

    public sealed class LaminarReceiver : IDisposable
    {
        private IntPtr _handle;

        private LaminarReceiver(IntPtr handle) => _handle = handle;

        public static LaminarReceiver CreateD3D11(IntPtr id3d11Device)
        {
            IntPtr h = Native.laminar_receiver_create_d3d11(id3d11Device);
            if (h == IntPtr.Zero) throw new InvalidOperationException("Failed to create D3D11 Laminar receiver.");
            return new LaminarReceiver(h);
        }

        public static LaminarReceiver CreateCpu()
        {
            IntPtr h = Native.laminar_receiver_create_cpu();
            if (h == IntPtr.Zero) throw new InvalidOperationException("Failed to create CPU Laminar receiver.");
            return new LaminarReceiver(h);
        }

        public PollStatus PollD3D11(SelectorMode mode, string pinnedName, out IntPtr texture, out FrameInfo info)
        {
            EnsureAlive();
            return (PollStatus)Native.laminar_receiver_poll_d3d11(_handle, (uint)mode, pinnedName ?? string.Empty, out texture, out info);
        }

        public PollStatus PollPixels(SelectorMode mode, string pinnedName, byte[] outBuffer, out FrameInfo info)
        {
            EnsureAlive();
            return (PollStatus)Native.laminar_receiver_poll_rgba(
                _handle, (uint)mode, pinnedName ?? string.Empty, outBuffer, (UIntPtr)outBuffer.Length, out info);
        }

        public uint PollAudio(float[] outSamples, uint maxFrames, out AudioInfo info)
        {
            EnsureAlive();
            return Native.laminar_receiver_poll_audio(_handle, outSamples, maxFrames, out info);
        }

        public void Disconnect()
        {
            if (_handle != IntPtr.Zero) Native.laminar_receiver_disconnect(_handle);
        }

        private void EnsureAlive()
        {
            if (_handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(LaminarReceiver));
        }

        public void Dispose()
        {
            if (_handle != IntPtr.Zero)
            {
                Native.laminar_receiver_destroy(_handle);
                _handle = IntPtr.Zero;
            }
            GC.SuppressFinalize(this);
        }

        ~LaminarReceiver() => Dispose();
    }
}
