// Minimal C# / .NET Laminar sender example (Dual mode: Laminar v1 + Spout2).
// Copy bindings/csharp/Laminar.cs and bin/laminar.dll into your project (or Unity Assets/Plugins).

using System;
using System.Threading;
using PlexusForge.Laminar;

class Program
{
    static void Main()
    {
        const uint width = 320;
        const uint height = 180;
        var pixels = new byte[width * height * 4];

        Console.WriteLine($"Laminar SDK v{LaminarApi.Version} — broadcasting 'Laminar C# Example'...");
        using var sender = LaminarSender.CreateCpu("Laminar C# Example", BroadcastMode.Dual);

        for (int frame = 0; frame < 180; frame++)
        {
            byte pulse = (byte)((frame * 5) & 0xFF);
            for (int i = 0; i < pixels.Length; i += 4)
            {
                pixels[i + 0] = 255;   // B (#3CA0FF)
                pixels[i + 1] = 160;   // G
                pixels[i + 2] = pulse; // R animated
                pixels[i + 3] = 255;   // A
            }
            sender.SubmitPixels(pixels, width, height, width * 4);
            Thread.Sleep(16);
        }
    }
}
