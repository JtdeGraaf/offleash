#nullable disable
// Added to the copy of a WPF program that is tried in Offleash. Its window is then never on screen.
namespace OffleashAdded
{
    using System;
    using System.Runtime.CompilerServices;
    using System.Runtime.InteropServices;
    using System.Windows.Input;
    using System.Windows.Interop;
    using System.Windows.Media;

    internal static class WindowOutOfSight
    {
        private const int FirstOfMouse = 0x200;
        private const int LastOfMouse = 0x20E;

        [ModuleInitializer]
        internal static void Start()
        {
            // WPF draws nothing with the graphics card while nobody can see the window.
            RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
            ComponentDispatcher.ThreadFilterMessage += PassOnMouse;
        }

        // WPF leaves out what the mouse does when that of the user is somewhere else, unless the window holds the mouse.
        private static void PassOnMouse(ref MSG message, ref bool isHandled)
        {
            // A library of the program can have this too.
            if (isHandled || message.message < FirstOfMouse || message.message > LastOfMouse || GetCapture() != IntPtr.Zero)
            {
                return;
            }
            SetCapture(message.hwnd);
            DispatchMessage(ref message);
            if (Mouse.Captured == null)
            {
                ReleaseCapture();
            }
            isHandled = true;
        }

        [DllImport("user32.dll")]
        private static extern IntPtr GetCapture();

        [DllImport("user32.dll")]
        private static extern IntPtr SetCapture(IntPtr window);

        [DllImport("user32.dll")]
        private static extern bool ReleaseCapture();

        [DllImport("user32.dll", EntryPoint = "DispatchMessageW")]
        private static extern IntPtr DispatchMessage(ref MSG message);
    }
}
