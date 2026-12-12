using System.Reflection;
using System.Runtime.Versioning;

[assembly: AssemblyTitle("GlideBar")]
[assembly: AssemblyProduct("GlideBar")]
[assembly: AssemblyVersion("1.0.0.0")]
[assembly: AssemblyFileVersion("1.0.0.0")]
[assembly: TargetFramework(".NETFramework,Version=v4.8")]

namespace GlideBar {
    public static class Distribution {
        public const string Package = "GlideBar-win-x64.zip";
        private const string Portable = "work/portable/";
        private const string Engine = Portable + "Engine/$R1/";
        private const string Mods = Portable + "AppData/Engine/Mods/";

        // 打包与安装共用文件清单。保留用户设置和调试符号。
        public static readonly string[] Files = {
            Portable + "windhawk.exe", Portable + "windhawk.ini",
            Portable + "AppData/settings.ini", Portable + "AppData/Engine/settings.ini",
            Engine + "engine.ini",
            Engine + "32/msdia140_windhawk.dll", Engine + "32/symsrv_windhawk.dll",
            Engine + "32/symsrv.yes", Engine + "32/windhawk.dll",
            Engine + "64/msdia140_windhawk.dll", Engine + "64/symsrv_windhawk.dll",
            Engine + "64/symsrv.yes", Engine + "64/windhawk.dll",
            Mods + "64/libc++.whl", Mods + "64/libunwind.whl",
            Mods + "64/windhawk-mod-shim.dll", Mods + "64/glidebar.dll", Mods + "glidebar.ini",
            "GlideBar.exe"
        };
    }
}
