/*
 * Minimal C99 Laminar sender example (Dual mode: Laminar v1 + Spout2 + synced audio).
 * Build (MSVC):
 *   cl /W4 /WX /I..\include c_sender.c ..\lib\laminar.dll.lib
 */
#include "laminar.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

int main(int argc, char **argv) {
    int max_frames = 120;
    for (int i = 1; i + 1 < argc; ++i) {
        if (strcmp(argv[i], "--frames") == 0) {
            max_frames = atoi(argv[i + 1]);
            if (max_frames < 1) max_frames = 1;
        }
    }

    const uint32_t width = 320;
    const uint32_t height = 180;
    const uint32_t stride = width * 4;
    const uint32_t dxgi_bgra8 = 87;

    LaminarSender *sender = laminar_sender_create_cpu(
        "Laminar C Example",
        LAMINAR_BROADCAST_DUAL,
        LAMINAR_ALPHA_PREMULTIPLIED,
        LAMINAR_CS_SRGB
    );
    if (!sender) {
        fprintf(stderr, "Failed to create Laminar sender.\n");
        return 1;
    }

    uint8_t *pixels = (uint8_t *)malloc((size_t)stride * height);
    float audio[800 * 2];
    if (!pixels) {
        laminar_sender_destroy(sender);
        return 1;
    }

    printf("Laminar SDK v%s C99 example: sending %d frame(s)...\n", laminar_version(), max_frames);

    double phase = 0.0;
    const double step = 6.283185307179586 * 440.0 / 48000.0;
    for (int f = 0; f < max_frames; ++f) {
        uint8_t pulse = (uint8_t)((f * 6) & 0xFF);
        for (uint32_t y = 0; y < height; ++y) {
            for (uint32_t x = 0; x < width; ++x) {
                size_t idx = (size_t)y * stride + (size_t)x * 4;
                pixels[idx + 0] = 255;                /* B (#3CA0FF) */
                pixels[idx + 1] = 160;                /* G */
                pixels[idx + 2] = (uint8_t)(pulse);   /* R animated */
                pixels[idx + 3] = 255;                /* A */
            }
        }
        uint64_t ts = laminar_now_ns();
        if (!laminar_sender_submit_rgba(sender, pixels, width, height, stride, dxgi_bgra8, ts)) {
            fprintf(stderr, "submit_rgba failed at frame %d\n", f);
            break;
        }
        for (int s = 0; s < 800; ++s) {
            float sample = (float)(0.1 * sin(phase));
            audio[s * 2 + 0] = sample;
            audio[s * 2 + 1] = sample;
            phase += step;
        }
        laminar_sender_submit_audio(sender, audio, 800, 2, 48000, ts);
        Sleep(16);
    }

    free(pixels);
    laminar_sender_destroy(sender);
    printf("Done.\n");
    return 0;
}
