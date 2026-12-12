using System;
using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Threading;

namespace GlideBar.Tests;

public static class Exercise {
    [StructLayout(LayoutKind.Sequential)] struct Point { public int x,y; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int l,t,r,b; }
    [DllImport("user32")] static extern bool GetCursorPos(out Point p);
    [DllImport("user32")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] static extern bool IsZoomed(IntPtr h);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern IntPtr GetProp(IntPtr h, string key);
    [DllImport("user32")] static extern int GetSystemMetrics(int id);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr h, uint type);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32")] static extern bool PeekMessage(out MSG message, IntPtr hwnd, uint first, uint last, uint remove);
    [DllImport("user32")] static extern IntPtr DispatchMessage(ref MSG message);
    [StructLayout(LayoutKind.Sequential)] struct MSG {
        public IntPtr hwnd; public uint message; public UIntPtr wp; public IntPtr lp;
        public uint time; public Point point; public uint reserved;
    }
    [DllImport("user32")] static extern bool SystemParametersInfo(uint action, uint param, out Rect result, uint options);
    static int Field(string name) => (int)GetProp(bar, "GlideBar."+name);
    static IntPtr bar, app;
    static Rect initial,work;
    static int bottom, x, expectedY;
    static Stopwatch clock;
    static bool Moved() {
        if (!GetCursorPos(out var p) || p.x != x || p.y != expectedY) return true;
        return GetAsyncKeyState(1)<0 || GetAsyncKeyState(2)<0;
    }
    static void Position(int above) {
        expectedY = bottom-above;
        if (!SetCursorPos(x,expectedY)) throw new Exception("无法移动鼠标");
    }
    static void Wait(int ms, int phase) {
        var local=Stopwatch.StartNew();
        int prev=-1;
        do {
            if (Moved()) throw new Exception("用户正在操作鼠标，终止观测");
            if (!GetWindowRect(bar,out var r) || !GetWindowRect(app,out var a) ||
                !SystemParametersInfo(48,0,out var w,0)) throw new Exception("无法读取窗口状态");
            if (!w.Equals(work) || !a.Equals(initial)) throw new Exception("应用或工作区尺寸变化");
            if (GetForegroundWindow()!=app) throw new Exception("前台窗口改变");
            int current=Field("Phase");
            if (prev!=current) {
                Console.WriteLine($"{clock.ElapsedMilliseconds}ms y={expectedY} phase={current} top={r.t} starts={Field("Starts")} reverse={Field("Reversals")}");
                prev=current;
            }
            if (current==phase) {
                var under=GetAncestor(WindowFromPoint(new Point {x=x,y=expectedY}),2);
                if (current==4 && under!=bar)
                    throw new Exception($"任务栏未能接收鼠标操作。目标={under:X}，前台={app:X}，任务栏={bar:X}");
                return;
            }
            while(PeekMessage(out var msg, IntPtr.Zero,0,0,1)) DispatchMessage(ref msg);
            Thread.Sleep(3);
        } while (local.ElapsedMilliseconds<ms);
        if (phase!=0) throw new Exception($"没有进入阶段 {phase}，当前 {Field("Phase")}");
    }
    public static void Run(IntPtr hwnd, IntPtr foreground, int edge) {
        bar=hwnd; app=foreground;
        if (Field("Phase")<2) throw new Exception("GlideBar 未进入可交互状态");
        if (!GetCursorPos(out var p) || GetAsyncKeyState(1)<0 || GetAsyncKeyState(2)<0)
            throw new Exception("鼠标不可用");
        if (!GetWindowRect(app,out initial) || !SystemParametersInfo(48,0,out work,0))
            throw new Exception("无法取得基准尺寸");
        if (!GetWindowRect(bar, out var barRect)) throw new Exception("无法取得任务栏高度");
        int height = barRect.b - barRect.t;
        x=GetSystemMetrics(0)/6;
        bottom=GetSystemMetrics(1);
        if(work.b!=bottom) throw new Exception($"工作区底部 {work.b} 屏幕 {bottom}");
        Console.WriteLine($"工作区 {work.r}x{work.b}，应用高度 {initial.b-initial.t}，最大化 {IsZoomed(app)}");
        clock=Stopwatch.StartNew();
        try {
            Position(height+46); Wait(900,2);
            int start=Field("Starts"), rev=Field("Reversals");
            Position(edge+1); Wait(100,0);
            if (Field("Phase")!=2) throw new Exception("触发过早");
            Position(edge); Wait(240,3); Wait(400,4);
            Position(height*3/4); Wait(280,0);
            if(Field("Phase")!=4) throw new Exception("任务栏内部提前隐藏");
            if (GetAncestor(WindowFromPoint(new Point {x=x,y=expectedY}),2)!=bar)
                throw new Exception("任务栏内部无法接收鼠标操作");
            Position(height+56); Wait(300,5); Wait(450,2);
            Position(5); Wait(240,3); Wait(30,0);
            Position(height+46); Wait(280,5); Wait(45,0);
            Position(height/2); Wait(190,3); Wait(300,4);
            Position(height+46); Wait(300,5); Wait(450,2);
            if(Field("Starts")-start<6 || Field("Reversals")-rev<2)
                throw new Exception("未观察到两次反向");
            Console.WriteLine("应用边界、工作区、焦点、完整滑动、连续两次反向检查通过");
        } finally {
            if(!Moved()) SetCursorPos(p.x,p.y);
        }
    }

    [DllImport("user32")] static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    static void Pump(int ms) {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms) {
            while (PeekMessage(out var msg, IntPtr.Zero, 0, 0, 1)) DispatchMessage(ref msg);
            Thread.Sleep(4);
        }
    }
    static void AltTab() {
        keybd_event(0x12, 0, 0, UIntPtr.Zero); // VK_MENU down
        keybd_event(0x09, 0, 0, UIntPtr.Zero); // VK_TAB down
        Thread.Sleep(40);
        keybd_event(0x09, 0, 2, UIntPtr.Zero); // VK_TAB up
        keybd_event(0x12, 0, 2, UIntPtr.Zero); // VK_MENU up
        Pump(260);
    }
    static void AssertBoundsStable(IntPtr bg, Rect bgInit, IntPtr fg, Rect fgInit) {
        if (!GetWindowRect(bg, out var curBg) || !GetWindowRect(fg, out var curFg) ||
            !SystemParametersInfo(48, 0, out var curWork, 0))
            throw new Exception("无法读取遮挡测试窗口矩形");
        if (!curWork.Equals(work) || !curBg.Equals(bgInit) || !curFg.Equals(fgInit))
            throw new Exception("遮挡测试期间工作区或前后台窗口尺寸发生变化");
        if (GetForegroundWindow() != fg)
            throw new Exception($"前台焦点改变：期望 {fg:X}，实际 {GetForegroundWindow():X}");
    }
    static void WaitHitTaskbar(int ms, IntPtr bg, Rect bgInit, IntPtr fg, Rect fgInit) {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < ms) {
            if (Moved()) throw new Exception("用户正在操作鼠标，终止观测");
            AssertBoundsStable(bg, bgInit, fg, fgInit);
            var under = GetAncestor(WindowFromPoint(new Point { x = x, y = expectedY }), 2);
            if (Field("Phase") == 4 && under == bar) return;
            Pump(8);
        }
        var hit = GetAncestor(WindowFromPoint(new Point { x = x, y = expectedY }), 2);
        throw new Exception($"展开后鼠标未能命中任务栏。Phase={Field("Phase")}，目标={hit:X}，任务栏={bar:X}，前台={GetForegroundWindow():X}");
    }

    public static void RunOverlap(IntPtr hwnd, IntPtr background, IntPtr foreground, IntPtr occluder, int edge) {
        bar = hwnd; app = foreground;
        if (Field("Phase") < 2) throw new Exception("GlideBar 未进入可交互状态");
        if (!GetCursorPos(out var p) || GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0)
            throw new Exception("鼠标不可用");
        if (!GetWindowRect(background, out var bgInit) || !GetWindowRect(foreground, out initial) ||
            !SystemParametersInfo(48, 0, out work, 0) || !GetWindowRect(bar, out var barRect))
            throw new Exception("无法取得遮挡测试基准尺寸");
        int height = barRect.b - barRect.t;
        x = GetSystemMetrics(0) / 3;
        bottom = GetSystemMetrics(1);
        clock = Stopwatch.StartNew();
        try {
            for (int round = 1; round <= 3; round++) {
                // 使用 Alt+Tab 切出并切回前景小窗口，使背景最大化窗口保持占据屏幕底部。
                AltTab();
                if (GetForegroundWindow() != foreground) AltTab();
                if (GetForegroundWindow() != foreground)
                    throw new Exception($"第 {round} 轮 Alt+Tab 后未能回到前台小窗口");
                AssertBoundsStable(background, bgInit, foreground, initial);

                // 移离任务栏等待完全隐藏
                Position(height + 64);
                Wait(900, 2);

                // 进入底部第 edge 个物理像素触发呼出
                Position(edge);
                Wait(280, 3);
                Wait(450, 4);

                // 移至任务栏中间高度，并在此位置显示 280x130 无边框置顶遮挡窗口
                int midAbove = Math.Max(edge + 2, height / 2);
                Position(midAbove);
                WaitHitTaskbar(350, background, bgInit, foreground, initial);
                SetWindowPos(occluder, new IntPtr(-1), x - 140, bottom - midAbove - 65, 280, 130, 0x0010 | 0x0040);
                Pump(30);
                // 等待 GlideBar 约 64ms 复查并再次提升任务栏层级
                WaitHitTaskbar(400, background, bgInit, foreground, initial);

                // 离开任务栏收起，确认遮挡窗口仍在且重新呼出后依然可被任务栏覆盖
                Position(height + 70);
                Wait(350, 5);
                Wait(550, 2);
                var underHidden = GetAncestor(WindowFromPoint(new Point { x = x, y = bottom - midAbove }), 2);
                if (underHidden != occluder)
                    throw new Exception($"第 {round} 轮任务栏收起后遮挡窗口未留在预期位置：{underHidden:X}");

                Position(edge);
                Wait(280, 3);
                Wait(450, 4);
                Position(midAbove);
                WaitHitTaskbar(400, background, bgInit, foreground, initial);

                // 隐藏遮挡窗口准备下一轮
                ShowWindow(occluder, 0);
                Position(height + 70);
                Wait(350, 5);
                Wait(550, 2);
                Console.WriteLine($"第 {round} 轮 Alt+Tab 与置顶遮挡复现验证通过");
            }
        } finally {
            ShowWindow(occluder, 0);
            if (!Moved()) SetCursorPos(p.x, p.y);
        }
    }
}
