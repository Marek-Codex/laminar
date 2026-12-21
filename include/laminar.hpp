/*
 * Laminar C++17 Header-Only RAII Wrapper (v1.2.0)
 * Wraps include/laminar.h with movable, non-copyable handles and zero external dependencies.
 *
 * Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
 */
#pragma once

#include "laminar.h"

#include <cstdint>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace laminar {

inline const char *version() noexcept {
    return laminar_version();
}

inline uint64_t now_ns() noexcept {
    return laminar_now_ns();
}

inline uint32_t clean_orphans() noexcept {
    return laminar_clean_orphans();
}

inline std::string discover_json() {
    char *raw = laminar_discover_json();
    if (!raw) {
        return "[]";
    }
    std::string out(raw);
    laminar_free_string(raw);
    return out;
}

class Sender {
public:
    Sender() noexcept = default;

    static Sender create_d3d11(
        void *id3d11_device,
        const std::string &name_utf8,
        LaminarBroadcastMode mode = LAMINAR_BROADCAST_DUAL,
        LaminarAlphaMode alpha = LAMINAR_ALPHA_PREMULTIPLIED,
        LaminarColorSpace color_space = LAMINAR_CS_SRGB
    ) {
        LaminarSender *ptr = laminar_sender_create_d3d11(
            id3d11_device,
            name_utf8.c_str(),
            static_cast<uint32_t>(mode),
            static_cast<uint32_t>(alpha),
            static_cast<uint32_t>(color_space)
        );
        if (!ptr) {
            throw std::runtime_error("laminar_sender_create_d3d11 failed");
        }
        return Sender(ptr);
    }

    static Sender create_cpu(
        const std::string &name_utf8,
        LaminarBroadcastMode mode = LAMINAR_BROADCAST_DUAL,
        LaminarAlphaMode alpha = LAMINAR_ALPHA_PREMULTIPLIED,
        LaminarColorSpace color_space = LAMINAR_CS_SRGB
    ) {
        LaminarSender *ptr = laminar_sender_create_cpu(
            name_utf8.c_str(),
            static_cast<uint32_t>(mode),
            static_cast<uint32_t>(alpha),
            static_cast<uint32_t>(color_space)
        );
        if (!ptr) {
            throw std::runtime_error("laminar_sender_create_cpu failed");
        }
        return Sender(ptr);
    }

    ~Sender() {
        reset();
    }

    Sender(const Sender &) = delete;
    Sender &operator=(const Sender &) = delete;

    Sender(Sender &&other) noexcept : ptr_(std::exchange(other.ptr_, nullptr)) {}
    Sender &operator=(Sender &&other) noexcept {
        if (this != &other) {
            reset();
            ptr_ = std::exchange(other.ptr_, nullptr);
        }
        return *this;
    }

    explicit operator bool() const noexcept { return ptr_ != nullptr; }
    LaminarSender *native() const noexcept { return ptr_; }

    void reset() noexcept {
        if (ptr_) {
            laminar_sender_destroy(ptr_);
            ptr_ = nullptr;
        }
    }

    void set_alpha_mode(LaminarAlphaMode mode) noexcept {
        if (ptr_) {
            laminar_sender_set_alpha_mode(ptr_, static_cast<uint32_t>(mode));
        }
    }

    void set_color_space(LaminarColorSpace cs) noexcept {
        if (ptr_) {
            laminar_sender_set_color_space(ptr_, static_cast<uint32_t>(cs));
        }
    }

    bool submit_d3d11(void *id3d11_texture2d, uint64_t timestamp_ns = 0) noexcept {
        if (!ptr_) return false;
        const uint64_t ts = timestamp_ns ? timestamp_ns : now_ns();
        return laminar_sender_submit_d3d11(ptr_, id3d11_texture2d, ts) != 0;
    }

    bool submit_pixels(
        const uint8_t *bytes,
        uint32_t width,
        uint32_t height,
        uint32_t stride_bytes,
        uint32_t dxgi_format = 87, // DXGI_FORMAT_B8G8R8A8_UNORM
        uint64_t timestamp_ns = 0
    ) noexcept {
        if (!ptr_) return false;
        const uint64_t ts = timestamp_ns ? timestamp_ns : now_ns();
        return laminar_sender_submit_rgba(ptr_, bytes, width, height, stride_bytes, dxgi_format, ts) != 0;
    }

    bool submit_audio(
        const float *interleaved_f32,
        uint32_t frames,
        uint32_t channels,
        uint32_t sample_rate,
        uint64_t timestamp_ns = 0
    ) noexcept {
        if (!ptr_) return false;
        const uint64_t ts = timestamp_ns ? timestamp_ns : now_ns();
        return laminar_sender_submit_audio(ptr_, interleaved_f32, frames, channels, sample_rate, ts) != 0;
    }

private:
    explicit Sender(LaminarSender *ptr) noexcept : ptr_(ptr) {}
    LaminarSender *ptr_ = nullptr;
};

class Receiver {
public:
    Receiver() noexcept = default;

    static Receiver create_d3d11(void *id3d11_device) {
        LaminarReceiver *ptr = laminar_receiver_create_d3d11(id3d11_device);
        if (!ptr) {
            throw std::runtime_error("laminar_receiver_create_d3d11 failed");
        }
        return Receiver(ptr);
    }

    static Receiver create_cpu() {
        LaminarReceiver *ptr = laminar_receiver_create_cpu();
        if (!ptr) {
            throw std::runtime_error("laminar_receiver_create_cpu failed");
        }
        return Receiver(ptr);
    }

    ~Receiver() {
        reset();
    }

    Receiver(const Receiver &) = delete;
    Receiver &operator=(const Receiver &) = delete;

    Receiver(Receiver &&other) noexcept : ptr_(std::exchange(other.ptr_, nullptr)) {}
    Receiver &operator=(Receiver &&other) noexcept {
        if (this != &other) {
            reset();
            ptr_ = std::exchange(other.ptr_, nullptr);
        }
        return *this;
    }

    explicit operator bool() const noexcept { return ptr_ != nullptr; }
    LaminarReceiver *native() const noexcept { return ptr_; }

    void disconnect() noexcept {
        if (ptr_) {
            laminar_receiver_disconnect(ptr_);
        }
    }

    void reset() noexcept {
        if (ptr_) {
            laminar_receiver_destroy(ptr_);
            ptr_ = nullptr;
        }
    }

    LaminarPollStatus poll_d3d11(
        LaminarSelectorMode mode,
        const std::string &pinned_name,
        void **out_texture,
        LaminarFrameInfo *out_info = nullptr
    ) noexcept {
        if (!ptr_) return LAMINAR_POLL_DISCONNECTED;
        return static_cast<LaminarPollStatus>(laminar_receiver_poll_d3d11(
            ptr_,
            static_cast<uint32_t>(mode),
            pinned_name.c_str(),
            out_texture,
            out_info
        ));
    }

    LaminarPollStatus poll_pixels(
        LaminarSelectorMode mode,
        const std::string &pinned_name,
        std::vector<uint8_t> &out_buffer,
        LaminarFrameInfo *out_info = nullptr
    ) noexcept {
        if (!ptr_) return LAMINAR_POLL_DISCONNECTED;
        return static_cast<LaminarPollStatus>(laminar_receiver_poll_rgba(
            ptr_,
            static_cast<uint32_t>(mode),
            pinned_name.c_str(),
            out_buffer.data(),
            out_buffer.size(),
            out_info
        ));
    }

    uint32_t poll_audio(
        float *out_samples,
        uint32_t max_frames,
        LaminarAudioInfo *out_info = nullptr
    ) noexcept {
        if (!ptr_) return 0;
        return laminar_receiver_poll_audio(ptr_, out_samples, max_frames, out_info);
    }

private:
    explicit Receiver(LaminarReceiver *ptr) noexcept : ptr_(ptr) {}
    LaminarReceiver *ptr_ = nullptr;
};

} // namespace laminar
