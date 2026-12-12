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
}
