using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

namespace GlideBar {
    internal sealed class Taskbar {
        [StructLayout(LayoutKind.Sequential)]
        private struct AppBarData {
            public int size;
            public IntPtr window;
            public uint callback, edge;
            public int left, top, right, bottom;
            public IntPtr value;
        }

        [DllImport("shell32.dll")]
        private static extern UIntPtr SHAppBarMessage(uint message, ref AppBarData data);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr FindWindow(string name, string title);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr GetProp(IntPtr hwnd, string name);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern uint RegisterWindowMessage(string name);
        [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wp,
            IntPtr lp, uint flags, uint timeout, out IntPtr result);

        private static readonly string Portable = Path.Combine(Preferences.Root, @"work\portable");
        private static readonly string Exe = Path.Combine(Portable, "windhawk.exe");
        private static readonly uint Configure = RegisterWindowMessage("GlideBar.Settings.1");
        private Process process;
        private bool restore;
        private IntPtr configured;

        private static IntPtr Window { get { return FindWindow("Shell_TrayWnd", null); } }
        private static int Phase(IntPtr hwnd) {
            return hwnd == IntPtr.Zero ? 0 : GetProp(hwnd, "GlideBar.Phase").ToInt32();
        }
        private static int State(bool? enable = null) {
            var d = new AppBarData { size = Marshal.SizeOf(typeof(AppBarData)), window = Window };
            if (d.window == IntPtr.Zero) throw new InvalidOperationException("无法访问当前桌面的任务栏。");
            int current = (int)SHAppBarMessage(4, ref d).ToUInt32();
            if (!enable.HasValue || ((current & 1) != 0) == enable.Value) return current;
            d.value = new IntPtr(enable.Value ? current | 1 : current & ~1);
            SHAppBarMessage(10, ref d);
            int applied = State();
            if (((applied & 1) != 0) != enable.Value)
                throw new InvalidOperationException("Windows 未应用任务栏自动隐藏设置。");
            return applied;
        }

        public bool Active { get { return process != null || restore; } }
        public bool Running { get { return process != null && !process.HasExited; } }
        public static bool WindhawkInUse() {
            var processes = Process.GetProcessesByName("windhawk");
            foreach (var item in processes) item.Dispose();
            return processes.Length > 0;
        }

        private static Process Launch(string args) {
            return Process.Start(new ProcessStartInfo(Exe, args) {
                WorkingDirectory = Portable, UseShellExecute = false,
                WindowStyle = ProcessWindowStyle.Hidden, CreateNoWindow = true
            });
        }

        public void Apply(Preferences values) {
            values.Validate();
            var window = Window;
            IntPtr result;
            int wp = values.Edge | (values.Show << 8) | (values.Fullscreen ? 1 << 18 : 0);
            int lp = values.Hide | (values.Leave << 10);
            var receiver = GetProp(window, "GlideBar.SettingsWindow");
            if (!Running || Phase(window) < 2 || Configure == 0 || receiver == IntPtr.Zero)
                throw new InvalidOperationException("扩展尚未就绪，请检查系统动画和自动隐藏设置。");
            if (SendMessageTimeout(receiver, Configure, new IntPtr(wp), new IntPtr(lp),
                    0x22, 1000, out result) == IntPtr.Zero)
                throw new InvalidOperationException("任务栏未响应设置请求，Windows 错误码 " + Marshal.GetLastWin32Error());
            if (result.ToInt64() != 1) throw new InvalidOperationException("任务栏拒绝了这组设置。");
            configured = receiver;
        }

        public bool Refresh(Preferences values) {
            var window = Window;
            if (Phase(window) < 2) {
                configured = IntPtr.Zero;
                return false;
            }
            if (GetProp(window, "GlideBar.SettingsWindow") != configured) Apply(values);
            return true;
        }

        public async Task Start(Preferences values, CancellationToken token) {
            if (Active || WindhawkInUse() || Phase(Window) != 0)
                throw new InvalidOperationException("Windhawk 已在运行。请退出已有实例后启用 GlideBar。");
            if (!File.Exists(Exe) || !File.Exists(Path.Combine(Portable, @"AppData\Engine\Mods\64\glidebar.dll")))
                throw new FileNotFoundException("缺少便携组件，请重新解压完整发布包或运行 Build.ps1。");
            bool ready = false;
            try {
                restore = (State() & 1) == 0;
                if (restore) {
                    State(true);
                    await Task.Delay(650, token);
                }
                token.ThrowIfCancellationRequested();
                if (WindhawkInUse()) throw new InvalidOperationException("已有 Windhawk 实例启动。");
                process = Launch("-tray-only");
                var clock = Stopwatch.StartNew();
                while (Phase(Window) < 2) {
                    if (!Running) throw new InvalidOperationException("便携版 Windhawk 已提前退出。");
                    if (clock.Elapsed.TotalSeconds >= 30)
                        throw new TimeoutException("扩展未就绪，请检查 Windows 动画效果、任务栏位置和调试符号下载。");
                    await Task.Delay(100, token);
                }
                Apply(values);
                ready = true;
            } finally {
                if (!ready) await Stop();
            }
        }

        public void RestoreAutoHide() {
            if (restore) {
                State(false);
                restore = false;
            }
        }

        public async Task Stop() {
            try {
                if (Running) {
                    using (var exit = Launch("-exit -wait")) {
                        bool ended = await Task.Run(() => exit.WaitForExit(10000) && process.WaitForExit(3000));
                        if (!ended) throw new TimeoutException("便携版 Windhawk 尚未退出，请从系统托盘退出该实例。");
                    }
                }
                if (process != null) process.Dispose();
                process = null;
                configured = IntPtr.Zero;
            } finally {
                RestoreAutoHide();
            }
        }
    }
}
