using System;
using System.IO;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;

namespace GlideBar {
    [DataContract]
    internal sealed class Preferences {
        [DataMember] public int Edge = 8;
        [DataMember] public int Show = 165;
        [DataMember] public int Hide = 145;
        [DataMember] public int Leave = 28;
        [DataMember] public bool Fullscreen = true;
        [DataMember] public bool Automatic;

        public static readonly string Root = AppDomain.CurrentDomain.BaseDirectory;
        public static readonly string Data = Path.Combine(Root, "data");
        private static readonly string FileName = Path.Combine(Data, "settings.json");
        private static readonly DataContractJsonSerializer Json = new DataContractJsonSerializer(typeof(Preferences));

        public void Validate() {
            if (Edge < 1 || Edge > 32 || Show < 60 || Show > 500 || Hide < 60 ||
                Hide > 500 || Leave < 0 || Leave > 500)
                throw new InvalidDataException("任务栏参数超出可用范围。");
        }

        public static Preferences Load() {
            var settings = new Preferences();
            if (File.Exists(FileName)) {
                using (var file = File.OpenRead(FileName))
                    settings = (Preferences)Json.ReadObject(file);
                if (settings == null) throw new InvalidDataException("无法读取 data/settings.json。");
            }
            settings.Validate();
            return settings;
        }

        public Preferences Copy() { return (Preferences)MemberwiseClone(); }

        public void Save() {
            Validate();
            Directory.CreateDirectory(Data);
            string stage = FileName + ".new";
            using (var file = File.Create(stage)) {
                Json.WriteObject(file, this);
                file.Flush(true);
            }
            if (File.Exists(FileName)) File.Replace(stage, FileName, null);
            else File.Move(stage, FileName);
        }
    }
}
