/*
 * Laminar C99 / C++ SDK Header (v1.0.0)
 * Zero-copy GPU video & lock-free synced PCM audio IPC for Windows,
 * with built-in wire-level Spout2 compatibility.
 *
 * Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
 */
#ifndef LAMINAR_H
#define LAMINAR_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32) && defined(LAMINAR_BUILDING_DLL)
#define LAMINAR_API __declspec(dllexport)
#elif defined(_WIN32) && !defined(LAMINAR_STATIC)
#define LAMINAR_API __declspec(dllimport)
#else
#define LAMINAR_API
#endif

typedef struct LaminarSender LaminarSender;
typedef struct LaminarReceiver LaminarReceiver;

typedef enum LaminarBroadcastMode {
    LAMINAR_BROADCAST_DUAL = 0,
    LAMINAR_BROADCAST_LAMINAR_ONLY = 1,
    LAMINAR_BROADCAST_SPOUT2_ONLY = 2
} LaminarBroadcastMode;

typedef enum LaminarAlphaMode {
    LAMINAR_ALPHA_PREMULTIPLIED = 0,
    LAMINAR_ALPHA_STRAIGHT = 1,
    LAMINAR_ALPHA_OPAQUE = 2
} LaminarAlphaMode;

typedef enum LaminarColorSpace {
    LAMINAR_CS_SRGB = 0,
    LAMINAR_CS_LINEAR_SRGB = 1,
    LAMINAR_CS_HDR10_PQ = 2,
    LAMINAR_CS_HDR_SCRGB = 3
} LaminarColorSpace;

typedef enum LaminarSelectorMode {
    LAMINAR_SELECT_PINNED = 0,
    LAMINAR_SELECT_ACTIVE_SPOUT2 = 1,
    LAMINAR_SELECT_FIRST_AVAILABLE = 2
} LaminarSelectorMode;

typedef enum LaminarPollStatus {
    LAMINAR_POLL_DISCONNECTED = 0,
    LAMINAR_POLL_NO_NEW_FRAME = 1,
    LAMINAR_POLL_UPDATED = 2
} LaminarPollStatus;

typedef struct LaminarFrameInfo {
    uint32_t width;
    uint32_t height;
    uint32_t dxgi_format;
    uint32_t alpha_mode;
    uint32_t color_space;
    uint32_t protocol; /* 1 = Laminar v1, 2 = Spout2 */
    uint64_t frame_number;
    uint64_t timestamp_ns;
    int32_t has_audio;
    int32_t cross_gpu_fallback;
} LaminarFrameInfo;

typedef struct LaminarAudioInfo {
    uint32_t sample_rate;
    uint32_t channels;
    uint32_t frames;
    uint64_t timestamp_ns;
} LaminarAudioInfo;

/* Library metadata, monotonic QPC clock, and dead-sender orphan cleanup */
LAMINAR_API const char *laminar_version(void);
LAMINAR_API uint64_t laminar_now_ns(void);
LAMINAR_API uint32_t laminar_clean_orphans(void);

/* Returns a UTF-8 JSON array of active Laminar & Spout2 streams. Free with laminar_free_string. */
LAMINAR_API char *laminar_discover_json(void);
LAMINAR_API void laminar_free_string(char *ptr);

/* Sender lifecycle */
LAMINAR_API LaminarSender *laminar_sender_create_d3d11(
    void *id3d11_device,
    const char *name_utf8,
    uint32_t broadcast_mode,
    uint32_t alpha_mode,
    uint32_t color_space
);

LAMINAR_API LaminarSender *laminar_sender_create_cpu(
    const char *name_utf8,
    uint32_t broadcast_mode,
    uint32_t alpha_mode,
    uint32_t color_space
);

/* Submit an ID3D11Texture2D* directly (zero-copy GPU-to-GPU). Returns 1 on success. */
LAMINAR_API int32_t laminar_sender_submit_d3d11(
    LaminarSender *sender,
    void *id3d11_texture2d,
    uint64_t timestamp_ns
);

/* Submit tightly packed or strided RGBA8/BGRA8 CPU pixels. Returns 1 on success. */
LAMINAR_API int32_t laminar_sender_submit_rgba(
    LaminarSender *sender,
    const uint8_t *rgba_bytes,
    uint32_t width,
    uint32_t height,
    uint32_t stride_bytes,
    uint32_t dxgi_format,
    uint64_t timestamp_ns
);

/* Submit interleaved float32 PCM audio to the lock-free broadcast ring. Returns 1 on success. */
LAMINAR_API int32_t laminar_sender_submit_audio(
    LaminarSender *sender,
    const float *interleaved_f32,
    uint32_t frames,
    uint32_t channels,
    uint32_t sample_rate,
    uint64_t timestamp_ns
);

LAMINAR_API void laminar_sender_set_alpha_mode(LaminarSender *sender, uint32_t alpha_mode);
LAMINAR_API void laminar_sender_set_color_space(LaminarSender *sender, uint32_t color_space);
LAMINAR_API void laminar_sender_destroy(LaminarSender *sender);

/* Receiver lifecycle */
LAMINAR_API LaminarReceiver *laminar_receiver_create_d3d11(void *id3d11_device);
LAMINAR_API LaminarReceiver *laminar_receiver_create_cpu(void);

/*
 * Polls the selected sender. On LAMINAR_POLL_UPDATED, *out_texture receives a borrowed
 * ID3D11Texture2D* valid until the next poll or destroy call.
 */
LAMINAR_API int32_t laminar_receiver_poll_d3d11(
    LaminarReceiver *receiver,
    uint32_t selector_mode,
    const char *pinned_name_utf8,
    void **out_texture,
    LaminarFrameInfo *out_info
);

/* Polls and downloads into a caller-provided RGBA8/BGRA8 CPU buffer. */
LAMINAR_API int32_t laminar_receiver_poll_rgba(
    LaminarReceiver *receiver,
    uint32_t selector_mode,
    const char *pinned_name_utf8,
    uint8_t *out_bytes,
    size_t out_capacity,
    LaminarFrameInfo *out_info
);

/*
 * Reads newly published interleaved float32 PCM audio frames.
 * Returns number of frames written into out_samples (0 if none available).
 */
LAMINAR_API uint32_t laminar_receiver_poll_audio(
    LaminarReceiver *receiver,
    float *out_samples,
    uint32_t max_frames,
    LaminarAudioInfo *out_info
);

LAMINAR_API void laminar_receiver_disconnect(LaminarReceiver *receiver);
LAMINAR_API void laminar_receiver_destroy(LaminarReceiver *receiver);

#ifdef __cplusplus
}
#endif

#endif /* LAMINAR_H */
