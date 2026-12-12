using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows.Interop;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Threading;
using Forms = System.Windows.Forms;

namespace GlideBar {
    internal sealed class Program {
        private readonly Window window;
        private readonly Taskbar taskbar = new Taskbar();
        private readonly Forms.NotifyIcon tray;
        private readonly DispatcherTimer monitor = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        private readonly DispatcherTimer save = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(140) };
        private readonly DispatcherTimer schedule = new DispatcherTimer { Interval = TimeSpan.FromHours(24) };
        private Preferences settings;
        private CancellationTokenSource startup, request;
        private Release available;
        private byte[] package;
        private bool busy, quitting, syncing, exitAfterStart;
        private bool restart;

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr SendMessage(IntPtr hwnd, int message, IntPtr wp, IntPtr lp);

        [STAThread]
        public static void Main() {
            bool first;
            using (var signal = new EventWaitHandle(false, EventResetMode.AutoReset, @"Local\GlideBar.Show.1", out first)) {
                if (!first) { signal.Set(); return; }
                try {
                    var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                    Updates.ClearPrevious();
                    var panel = new Program();
                    var registration = ThreadPool.RegisterWaitForSingleObject(signal,
                        (state, timeout) => app.Dispatcher.BeginInvoke(new Action(panel.Show)), null, -1, false);
                    try {
                        app.SessionEnding += (s, e) => panel.taskbar.RestoreAutoHide();
                        app.Run(panel.window);
                    } finally {
                        registration.Unregister(null);
                        panel.tray.Dispose();
                    }
                    if (panel.restart) {
                        signal.Dispose();
                        Process.Start(Path.Combine(Preferences.Root, "GlideBar.exe"));
                    }
                } catch (Exception error) {
                    MessageBox.Show(error.GetBaseException().Message, "GlideBar", MessageBoxButton.OK, MessageBoxImage.Error);
                    Environment.ExitCode = 1;
                }
            }
        }

        private T Control<T>(string name) where T : FrameworkElement { return (T)window.FindName(name); }
        private TextBlock Label(string name) { return Control<TextBlock>(name); }
        private CheckBox Switch(string name) { return Control<CheckBox>(name); }
        private Slider Range(string name) { return Control<Slider>(name); }
        private Button Button(string name) { return Control<Button>(name); }

        private Program() {
            settings = Preferences.Load();
            using (var input = Assembly.GetExecutingAssembly().GetManifestResourceStream("GlideBar.MainWindow.xaml"))
                window = (Window)XamlReader.Load(input);
            window.Height = Math.Min(window.Height, SystemParameters.WorkArea.Height - 12);
            tray = new Forms.NotifyIcon {
                Text = "GlideBar · 任务栏设置", ContextMenuStrip = new Forms.ContextMenuStrip()
            };
            tray.ContextMenuStrip.Items.Add("打开设置", null, (s, e) => Show());
            tray.ContextMenuStrip.Items.Add("退出 GlideBar", null, (s, e) => Exit(false));
            tray.MouseClick += (s, e) => { if (e.Button == Forms.MouseButtons.Left) Show(); };
            window.Closing += Closing;
            Label("Version").Text = "v" + Updates.Current;
            Label("CurrentVersion").Text = "GlideBar  " + Updates.Current;
            Label("UpdateState").Text = "尚未检查更新。";
            Control<RadioButton>("MotionTab").Checked += (s, e) => Page(false);
            Control<RadioButton>("UpdatesTab").Checked += (s, e) => Page(true);
            Fill(settings);
            Switch("Automatic").IsChecked = settings.Automatic;
            foreach (string name in new[] { "Edge", "Show", "Hide", "Leave" })
                Range(name).ValueChanged += (s, e) => {
                    if (syncing) return;
                    save.Stop();
                    save.Start();
                };
            save.Tick += (s, e) => SaveMotion();
            WatchSwitch("Fullscreen", (s, e) => { if (!syncing) SaveMotion(); });
            Button("Reset").Click += (s, e) => { Fill(new Preferences()); SaveMotion(); };
            WatchSwitch("Enabled", async (s, e) => {
                if (Switch("Enabled").IsChecked != taskbar.Active) await Toggle();
            });
            Button("Exit").Click += (s, e) => Exit(false);
            WatchSwitch("Automatic", (s, e) => {
                if (Switch("Automatic").IsChecked != settings.Automatic) SetAutomatic();
            });
            Button("Check").Click += async (s, e) => await Check(false);
            Button("Install").Click += async (s, e) => {
                if (package == null) await Check(true);
                if (package != null) Exit(true);
            };
            Button("Releases").Click += (s, e) => Process.Start(Updates.Page);
            schedule.Tick += async (s, e) => await Check(false);
            monitor.Tick += async (s, e) => await Monitor();
            window.Loaded += async (s, e) => {
                var icon = SendMessage(new WindowInteropHelper(window).Handle, 0x7f, IntPtr.Zero, IntPtr.Zero);
                if (icon != IntPtr.Zero) tray.Icon = (System.Drawing.Icon)System.Drawing.Icon.FromHandle(icon).Clone();
                if (settings.Automatic) {
                    schedule.Start();
                    await Check(false);
                }
            };
        }

        private void WatchSwitch(string name, RoutedEventHandler handler) {
            Switch(name).Checked += handler;
            Switch(name).Unchecked += handler;
        }

        private void Page(bool updates) {
            Control<StackPanel>("MotionPage").Visibility = updates ? Visibility.Collapsed : Visibility.Visible;
            Control<StackPanel>("UpdatesPage").Visibility = updates ? Visibility.Visible : Visibility.Collapsed;
        }

        private void Show() {
            if (quitting) return;
            window.Show();
            if (window.WindowState == WindowState.Minimized) window.WindowState = WindowState.Normal;
            window.Activate();
        }

        private void Closing(object sender, CancelEventArgs args) {
            if (quitting) { args.Cancel = true; return; }
            args.Cancel = true;
            if (taskbar.Active || busy) window.Hide();
            else Exit(false);
        }

        private void Fill(Preferences values) {
            syncing = true;
            Range("Edge").Value = values.Edge;
            Range("Show").Value = values.Show;
            Range("Hide").Value = values.Hide;
            Range("Leave").Value = values.Leave;
            Switch("Fullscreen").IsChecked = values.Fullscreen;
            syncing = false;
        }

        private bool SaveMotion() {
            save.Stop();
            var next = settings.Copy();
            next.Edge = (int)Range("Edge").Value;
            next.Show = (int)Range("Show").Value;
            next.Hide = (int)Range("Hide").Value;
            next.Leave = (int)Range("Leave").Value;
            next.Fullscreen = Switch("Fullscreen").IsChecked == true;
            try {
                next.Save();
                settings = next;
                if (taskbar.Running) taskbar.Apply(next);
                Label("SaveState").Text = taskbar.Running ? "设置已保存并生效。" : "设置已保存，启用后生效。";
                return true;
            } catch (Exception error) {
                Fill(settings);
                Label("SaveState").Text = error.Message;
                return false;
            }
        }

        private void Status(string title, string hint, bool active) {
            Label("Status").Text = title;
            Label("Hint").Text = hint;
            Control<System.Windows.Shapes.Ellipse>("StatusDot").Fill = active
                ? Brushes.SeaGreen : Brushes.SlateGray;
        }

        private void LockMotion(bool locked) {
            busy = locked;
            Switch("Enabled").IsEnabled = !locked;
            Switch("Fullscreen").IsEnabled = !locked;
            Button("Reset").IsEnabled = !locked;
            Control<Grid>("Sliders").IsEnabled = !locked;
            tray.Visible = locked || taskbar.Active;
        }

        private async Task Toggle() {
            if (busy || quitting) return;
            bool enabling = !taskbar.Active;
            LockMotion(true);
            try {
                if (save.IsEnabled && !SaveMotion() && enabling) return;
                if (enabling) {
                    Status("正在启用", "正在加载任务栏扩展，首次使用可能需要下载调试符号。", false);
                    startup = new CancellationTokenSource();
                    await taskbar.Start(settings, startup.Token);
                    Status("已启用", "关闭窗口后将继续在系统托盘运行。", true);
                    monitor.Start();
                } else {
                    monitor.Stop();
                    Status("正在停用", "正在恢复 Windows 任务栏设置。", false);
                    await taskbar.Stop();
                    Status("已停用", "已恢复启用前的任务栏设置。", false);
                }
            } catch (OperationCanceledException) when (exitAfterStart) {
                Status("已取消", "已取消启动。", false);
            } catch (Exception error) {
                Status("操作失败", error.Message, false);
                Show();
            } finally {
                if (startup != null) startup.Dispose();
                startup = null;
                Switch("Enabled").IsChecked = taskbar.Active;
                LockMotion(false);
                if (exitAfterStart) Exit(restart);
                else if (!taskbar.Active && !window.IsVisible) Show();
            }
        }

        private async Task Monitor() {
            if (busy || quitting) return;
            if (!taskbar.Running) {
                await Toggle();
                Status("已停用", "便携版 Windhawk 已退出。", false);
                Show();
                return;
            }
            try {
                if (taskbar.Refresh(settings)) Status("已启用", "关闭窗口后将继续在系统托盘运行。", true);
                else Status("等待任务栏就绪", "请检查 Windows 动画效果和任务栏自动隐藏设置。", false);
            } catch (Exception error) {
                Status("参数未生效", error.Message, false);
            }
        }

        private async void SetAutomatic() {
            var next = settings.Copy();
            next.Automatic = Switch("Automatic").IsChecked == true;
            try { next.Save(); }
            catch (Exception error) {
                Switch("Automatic").IsChecked = settings.Automatic;
                Label("UpdateState").Text = error.Message;
                return;
            }
            settings = next;
            CancelCheck();
            if (settings.Automatic) {
                schedule.Start();
                await Check(false);
            } else {
                schedule.Stop();
                Label("UpdateState").Text = "自动更新已关闭，可随时手动检查。";
            }
        }

        private void CancelCheck() {
            if (request != null) request.Cancel();
            request = null;
            package = null;
            available = null;
            Button("Check").IsEnabled = true;
            Button("Install").Visibility = Visibility.Collapsed;
        }

        private async Task Check(bool install) {
            if (request != null || quitting) return;
            using (var session = new CancellationTokenSource(TimeSpan.FromMinutes(2))) {
                request = session;
                Button("Check").IsEnabled = false;
                Button("Install").Visibility = Visibility.Collapsed;
                var label = Label("UpdateState");
                try {
                    if (!install) {
                        label.Text = "正在检查 GitHub 正式版…";
                        var release = await Updates.Latest(session.Token);
                        if (request != session) return;
                        available = null;
                        package = null;
                        if (release == null) {
                            label.Text = "尚未找到公开正式版，请稍后查看发布记录。";
                            return;
                        }
                        if (release.Version <= Updates.Current) {
                            label.Text = "当前已是最新版本。检查时间 " + DateTime.Now.ToString("HH:mm");
                            return;
                        }
                        available = release;
                        label.Text = "发现正式版 " + available.Tag + "。";
                    }
                    if (settings.Automatic || install) {
                        label.Text = "正在下载并校验 " + available.Tag + "…";
                        var data = await Updates.Download(available, session.Token);
                        if (request != session) return;
                        package = data;
                        label.Text = available.Tag + " 已下载并通过校验，将在退出时安装。";
                    }
                } catch (Exception error) {
                    if (request == session) label.Text = session.IsCancellationRequested
                        ? "检查更新超时，请稍后重试。" : "更新失败。 " + error.GetBaseException().Message;
                } finally {
                    if (request == session) {
                        request = null;
                        Button("Check").IsEnabled = true;
                        if (available != null) Button("Install").Visibility = Visibility.Visible;
                    }
                }
            }
        }

        private async void Exit(bool relaunch) {
            if (quitting) return;
            restart = relaunch;
            if (busy) {
                exitAfterStart = true;
                if (startup != null) startup.Cancel();
                return;
            }
            quitting = true;
            exitAfterStart = false;
            window.IsEnabled = false;
            monitor.Stop();
            schedule.Stop();
            var release = available;
            var data = package;
            CancelCheck();
            try {
                if (save.IsEnabled) SaveMotion();
                if (taskbar.Active) await taskbar.Stop();
                if (data != null && (settings.Automatic || relaunch))
                    await Task.Run(() => Updates.Install(release, data));
                tray.Visible = false;
                window.Closing -= Closing;
                Application.Current.Shutdown();
            } catch (Exception error) {
                quitting = restart = false;
                window.IsEnabled = true;
                LockMotion(false);
                Switch("Enabled").IsChecked = taskbar.Active;
                if (settings.Automatic) schedule.Start();
                if (taskbar.Active) monitor.Start();
                Status("退出未完成", error.Message, false);
                Label("UpdateState").Text = error.Message;
                Show();
            }
        }
    }
}
