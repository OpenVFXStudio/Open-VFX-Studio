# Gives a copy of electron.exe our name and icon (devElectron.mjs): what the taskbar, notifications, the volume mixer and
# Task Manager show come from the exe's own version text and icon. Through Windows' UpdateResource, no tool needed.
param(
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Icon,
  [Parameter(Mandatory)][string]$Name,
  [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class Stamp {
  delegate bool NameProc(IntPtr mod, IntPtr type, IntPtr name, IntPtr p);
  delegate bool LangProc(IntPtr mod, IntPtr type, IntPtr name, ushort lang, IntPtr p);
  [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr LoadLibraryEx(string f, IntPtr h, uint flags);
  [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr h);
  [DllImport("kernel32", CharSet = CharSet.Unicode)] static extern bool EnumResourceNames(IntPtr h, IntPtr type, NameProc f, IntPtr p);
  [DllImport("kernel32", CharSet = CharSet.Unicode)] static extern bool EnumResourceLanguages(IntPtr h, IntPtr type, IntPtr name, LangProc f, IntPtr p);
  [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr BeginUpdateResource(string f, bool deleteAll);
  [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool UpdateResource(IntPtr h, IntPtr type, IntPtr name, ushort lang, byte[] data, int size);
  [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool EndUpdateResource(IntPtr h, bool discard);

  const int ICON = 3, GROUP = 14, VERSION = 16;
  class Res { public string Text; public int Id; public ushort Lang; }

  static List<Res> All(string exe, int type) {
    var found = new List<Res>();
    var h = LoadLibraryEx(exe, IntPtr.Zero, 2 | 0x20); // as data
    if (h == IntPtr.Zero) throw new Win32Exception();
    EnumResourceNames(h, (IntPtr)type, (m, t, n, p) => {
      bool number = ((long)n >> 16) == 0;
      string text = number ? null : Marshal.PtrToStringUni(n);
      EnumResourceLanguages(h, t, n, (m2, t2, n2, lang, p2) => { found.Add(new Res { Text = text, Id = number ? (int)n : 0, Lang = lang }); return true; }, IntPtr.Zero);
      return true;
    }, IntPtr.Zero);
    FreeLibrary(h);
    return found;
  }

  static void Put(IntPtr h, int type, Res r, byte[] data) {
    var name = r.Text == null ? (IntPtr)r.Id : Marshal.StringToHGlobalUni(r.Text);
    if (!UpdateResource(h, (IntPtr)type, name, r.Lang, data, data == null ? 0 : data.Length)) throw new Win32Exception();
  }

  // VS_VERSIONINFO: blocks of length, value length, type, key, value, children, each on a 4-byte edge.
  static byte[] Block(string key, bool text, byte[] value, int valueLength, params byte[][] children) {
    var o = new MemoryStream(); var w = new BinaryWriter(o);
    w.Write((ushort)0); w.Write((ushort)valueLength); w.Write((ushort)(text ? 1 : 0));
    w.Write(Encoding.Unicode.GetBytes(key + "\0"));
    Pad(w); w.Write(value);
    foreach (var c in children) { Pad(w); w.Write(c); }
    var b = o.ToArray(); BitConverter.GetBytes((ushort)b.Length).CopyTo(b, 0); return b;
  }
  static void Pad(BinaryWriter w) { while (w.BaseStream.Length % 4 != 0) w.Write((byte)0); }
  static byte[] Version(string name, string version) {
    var n = Array.ConvertAll((version + ".0.0.0").Split('.'), s => { ushort v; return ushort.TryParse(s, out v) ? v : (ushort)0; });
    var f = new MemoryStream(); var w = new BinaryWriter(f);
    uint high = (uint)n[0] << 16 | n[1], low = (uint)n[2] << 16 | n[3];
    foreach (var v in new uint[] { 0xFEEF04BD, 0x10000, high, low, high, low, 0x3F, 0, 0x40004, 1, 0, 0, 0 }) w.Write(v);
    var strings = new List<byte[]>();
    foreach (var s in new[] { new[] { "FileDescription", name }, new[] { "ProductName", name }, new[] { "InternalName", name }, new[] { "OriginalFilename", name + ".exe" }, new[] { "CompanyName", "Open VFX Studio contributors" }, new[] { "FileVersion", version }, new[] { "ProductVersion", version } })
      strings.Add(Block(s[0], true, Encoding.Unicode.GetBytes(s[1] + "\0"), s[1].Length + 1));
    var none = new byte[0];
    return Block("VS_VERSION_INFO", false, f.ToArray(), (int)f.Length,
      Block("StringFileInfo", true, none, 0, Block("040904b0", true, none, 0, strings.ToArray())),
      Block("VarFileInfo", true, none, 0, Block("Translation", false, new byte[] { 9, 4, 0xB0, 4 }, 4)));
  }

  public static void Do(string exe, string ico, string name, string version) {
    var icons = All(exe, ICON); var groups = All(exe, GROUP); var versions = All(exe, VERSION);
    var file = File.ReadAllBytes(ico);
    int count = BitConverter.ToUInt16(file, 4);
    var group = new MemoryStream(); var g = new BinaryWriter(group);
    g.Write(file, 0, 6);
    ushort lang = groups.Count > 0 ? groups[0].Lang : (ushort)1033;
    var h = BeginUpdateResource(exe, false);
    if (h == IntPtr.Zero) throw new Win32Exception();
    foreach (var r in icons) Put(h, ICON, r, null);
    for (int i = 0; i < count; i++) {
      int at = 6 + i * 16;
      var picture = new byte[BitConverter.ToInt32(file, at + 8)];
      Array.Copy(file, BitConverter.ToInt32(file, at + 12), picture, 0, picture.Length);
      Put(h, ICON, new Res { Id = i + 1, Lang = lang }, picture);
      g.Write(file, at, 12); g.Write((ushort)(i + 1)); // the file's entry, with the picture's number for its place
    }
    if (groups.Count == 0) groups.Add(new Res { Id = 1, Lang = lang });
    foreach (var r in groups) Put(h, GROUP, r, group.ToArray());
    foreach (var r in versions) Put(h, VERSION, r, null);
    Put(h, VERSION, new Res { Id = 1, Lang = 1033 }, Version(name, version));
    if (!EndUpdateResource(h, false)) throw new Win32Exception();
  }
}
'@
[Stamp]::Do($Exe, $Icon, $Name, $Version)
