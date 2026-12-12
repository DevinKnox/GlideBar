using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;

namespace GlideBar {
    [DataContract]
    internal sealed class Asset {
        [DataMember(Name = "name")] public string Name { get; set; }
        [DataMember(Name = "size")] public long Size { get; set; }
        [DataMember(Name = "digest")] public string Digest { get; set; }
    }

    [DataContract]
    internal sealed class Release {
        [DataMember(Name = "tag_name", IsRequired = true)] public string Tag { get; set; }
        [DataMember(Name = "draft", IsRequired = true)] public bool Draft { get; set; }
        [DataMember(Name = "prerelease", IsRequired = true)] public bool Preview { get; set; }
        [DataMember(Name = "assets", IsRequired = true)] public Asset[] Assets { get; set; }
        public Version Version {
            get {
                Version value;
                if (Draft || Preview || string.IsNullOrEmpty(Tag) || !Tag.StartsWith("v") ||
                    !Version.TryParse(Tag.Substring(1), out value) || value.Build < 0 ||
                    value.Revision >= 0 || Tag != "v" + value)
                    throw new InvalidDataException("GitHub 正式版的版本标签不符合 v主版本.次版本.修订号 格式。");
                return value;
            }
        }
        public Asset Package {
            get {
                var asset = Assets.SingleOrDefault(a => a.Name == Distribution.Package);
                if (asset == null || asset.Size < 1 || asset.Size > 64L * 1024 * 1024 ||
                    asset.Digest == null || asset.Digest.Length != 71 || !asset.Digest.StartsWith("sha256:"))
                    throw new InvalidDataException("发布包或 GitHub SHA-256 校验信息不可用。");
                return asset;
            }
        }
    }

    internal static class Updates {
        private const string Repository = "DevinKnox/GlideBar";
        public const string Page = "https://github.com/" + Repository + "/releases";
        private const string Api = "https://api.github.com/repos/" + Repository + "/releases/latest";
        public static readonly Version Current = Version.Parse(typeof(Updates).Assembly.GetName().Version.ToString(3));
        private static readonly HttpClient Client = CreateClient();

        private static HttpClient CreateClient() {
            var client = new HttpClient(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false });
            client.DefaultRequestHeaders.UserAgent.ParseAdd("GlideBar/" + Current);
            client.Timeout = TimeSpan.FromSeconds(30);
            return client;
        }

        private static async Task<byte[]> Fetch(Uri uri, long limit, bool package, CancellationToken token) {
            for (int i = 0; i < 4; i++) {
                using (var response = await Client.GetAsync(uri, HttpCompletionOption.ResponseHeadersRead, token).ConfigureAwait(false)) {
                    if (response.StatusCode == HttpStatusCode.NotFound && !package) return null;
                    if ((int)response.StatusCode >= 300 && (int)response.StatusCode < 400 && package) {
                        var next = response.Headers.Location;
                        if (next == null || !next.IsAbsoluteUri || next.Scheme != Uri.UriSchemeHttps ||
                            next.Host != "release-assets.githubusercontent.com" || !next.IsDefaultPort || next.UserInfo != "")
                            throw new InvalidDataException("更新包的下载地址不在允许范围内。");
                        uri = next;
                        continue;
                    }
                    if (response.StatusCode == HttpStatusCode.Forbidden || (int)response.StatusCode == 429)
                        throw new HttpRequestException("GitHub 暂时限制了访问，请稍后重试。");
                    response.EnsureSuccessStatusCode();
                    if (response.Content.Headers.ContentLength > limit)
                        throw new InvalidDataException("GitHub 返回的文件超出大小限制。");
                    using (var stream = await response.Content.ReadAsStreamAsync().ConfigureAwait(false))
                    using (var memory = new MemoryStream()) {
                        var block = new byte[81920];
                        int count;
                        while ((count = await stream.ReadAsync(block, 0, block.Length, token).ConfigureAwait(false)) > 0) {
                            if (memory.Length + count > limit) throw new InvalidDataException("下载内容超出大小限制。");
                            memory.Write(block, 0, count);
                        }
                        return memory.ToArray();
                    }
                }
            }
            throw new InvalidDataException("下载重定向次数过多。");
        }

        public static async Task<Release> Latest(CancellationToken token) {
            byte[] bytes = await Fetch(new Uri(Api), 2 * 1024 * 1024, false, token).ConfigureAwait(false);
            if (bytes == null) return null;
            using (var input = new MemoryStream(bytes))
                return (Release)new DataContractJsonSerializer(typeof(Release)).ReadObject(input);
        }

        public static async Task<byte[]> Download(Release release, CancellationToken token) {
            var asset = release.Package;
            var path = Page + "/download/" + release.Tag + "/" + Distribution.Package;
            byte[] bytes = await Fetch(new Uri(path), asset.Size, true, token).ConfigureAwait(false);
            Verify(bytes, asset);
            return bytes;
        }

        internal static void Verify(byte[] bytes, Asset asset) {
            using (var sha = SHA256.Create()) {
                string hash = "sha256:" + BitConverter.ToString(sha.ComputeHash(bytes)).Replace("-", "");
                if (bytes.LongLength != asset.Size || !hash.Equals(asset.Digest, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("更新包校验失败，已停止安装。");
            }
        }

        public static void Install(Release release, byte[] bytes) {
            if (release.Version <= Current) throw new InvalidOperationException("只能安装较新的正式版。");
            Verify(bytes, release.Package);
            if (Taskbar.WindhawkInUse()) throw new InvalidOperationException("请退出 Windhawk 后更新。");
            ReplacePackage(Preferences.Root, bytes, release.Version);
        }

        internal static void ReplacePackage(string root, byte[] bytes, Version expected) {
            string stage = Path.Combine(root, "data", "update-" + Guid.NewGuid().ToString("N"));
            string backup = Path.Combine(stage, "previous");
            Directory.CreateDirectory(stage);
            var moved = new Stack<string>();
            bool keepBackup = false;
            try {
                using (var zip = new ZipArchive(new MemoryStream(bytes), ZipArchiveMode.Read)) {
                    long total = 0;
                    foreach (string relative in Distribution.Files) {
                        var entry = zip.GetEntry(relative);
                        if (entry == null || (total += entry.Length) > 128L * 1024 * 1024)
                            throw new InvalidDataException("发布包缺少文件或超出大小限制。");
                        string path = Path.Combine(stage, relative);
                        Directory.CreateDirectory(Path.GetDirectoryName(path));
                        entry.ExtractToFile(path);
                    }
                }
                var assembly = AssemblyName.GetAssemblyName(Path.Combine(stage, "GlideBar.exe"));
                if (assembly.Name != "GlideBar" || assembly.Version.ToString(3) != expected.ToString())
                    throw new InvalidDataException("程序版本与 GitHub 发布标签不匹配。");

                // 退出时同卷更名，最后替换当前运行的程序。替换失败时逐个恢复。
                foreach (string relative in Distribution.Files) {
                    var target = Path.Combine(root, relative);
                    var old = Path.Combine(backup, relative);
                    var file = Path.Combine(stage, relative);
                    Directory.CreateDirectory(Path.GetDirectoryName(old));
                    File.Move(target, old);
                    moved.Push(relative);
                    File.Move(file, target);
                }
            } catch {
                keepBackup = true;
                while (moved.Count > 0) {
                    string relative = moved.Pop();
                    string target = Path.Combine(root, relative);
                    if (File.Exists(target)) File.Move(target, Path.Combine(stage, relative));
                    File.Move(Path.Combine(backup, relative), target);
                }
                keepBackup = false;
                throw;
            } finally {
                if (!keepBackup && moved.Count == 0) Directory.Delete(stage, true);
            }
            // 原程序仍被当前进程使用，保留备份，下一次启动时清理。
            File.WriteAllText(Path.Combine(stage, "installed"), expected.ToString());
        }

        public static void ClearPrevious() {
            if (!Directory.Exists(Preferences.Data)) return;
            foreach (var folder in Directory.GetDirectories(Preferences.Data, "update-*")) {
                Guid id;
                if (Guid.TryParseExact(Path.GetFileName(folder).Substring(7), "N", out id) &&
                    File.Exists(Path.Combine(folder, "installed")) &&
                    (File.GetAttributes(folder) & FileAttributes.ReparsePoint) == 0)
                    Directory.Delete(folder, true);
            }
        }
    }
}
