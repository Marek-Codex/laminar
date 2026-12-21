/*
 * Minimal C++17 RAII Laminar sender + receiver round-trip example using laminar.hpp.
 * Build (MSVC):
 *   cl /std:c++17 /EHsc /W4 /WX /I..\include cpp_sender.cpp ..\lib\laminar.dll.lib
 */
#include "laminar.hpp"

#include <cstdint>
#include <iostream>
#include <string>
#include <vector>

int main() {
    try {
        std::cout << "Laminar SDK v" << laminar::version() << " C++17 RAII round-trip...\n";

        const std::string name = "Laminar C++ Example";
        auto sender = laminar::Sender::create_cpu(
            name,
            LAMINAR_BROADCAST_DUAL,
            LAMINAR_ALPHA_PREMULTIPLIED,
            LAMINAR_CS_SRGB
        );
        auto receiver = laminar::Receiver::create_cpu();

        const uint32_t w = 128;
        const uint32_t h = 72;
        const uint32_t stride = w * 4;
        std::vector<uint8_t> frame(static_cast<size_t>(stride) * h);
        for (size_t i = 0; i < frame.size(); i += 4) {
            frame[i + 0] = 0xFF; // B (#3CA0FF)
            frame[i + 1] = 0xA0; // G
            frame[i + 2] = 0x3C; // R
            frame[i + 3] = 0xFF; // A
        }

        if (!sender.submit_pixels(frame.data(), w, h, stride)) {
            std::cerr << "submit_pixels failed\n";
            return 1;
        }

        std::vector<uint8_t> out(frame.size(), 0);
        LaminarFrameInfo info{};
        const auto status = receiver.poll_pixels(LAMINAR_SELECT_PINNED, name, out, &info);
        if (status != LAMINAR_POLL_UPDATED) {
            std::cerr << "Expected LAMINAR_POLL_UPDATED, got " << static_cast<int>(status) << "\n";
            return 2;
        }

        if (info.width != w || info.height != h || out[0] != 0xFF || out[1] != 0xA0 || out[2] != 0x3C) {
            std::cerr << "Pixel mismatch in round-trip!\n";
            return 3;
        }

        std::cout << "OK: received " << info.width << "x" << info.height
                  << " (protocol=" << info.protocol << ", frame=" << info.frame_number << ")\n";
        std::cout << "Discovery: " << laminar::discover_json() << "\n";
        return 0;
    } catch (const std::exception &ex) {
        std::cerr << "Error: " << ex.what() << "\n";
        return 1;
    }
}
