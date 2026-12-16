using System.Text;

namespace Nostos.Win32.Services;

/// <summary>
/// The file a shortcut points at, read from the .lnk file itself.
///
/// A Startup-folder entry is a shortcut, and to find out whether its program is running the list
/// needs the program, not the shortcut. The shell's own way of asking is COM, which an
/// ahead-of-time build does not carry for this; the file format is documented (MS-SHLLINK) and the
/// target's local path sits at a fixed place in it, so it is read directly. A shortcut to
/// anything other than a local file (a URL, a Store app) has no such path and gives null.
/// </summary>
public static class ShortcutTarget
{
    private const int HeaderSize = 0x4C;
    private const uint HasLinkTargetIdList = 0x01;
    private const uint HasLinkInfo = 0x02;
    private const uint VolumeIdAndLocalBasePath = 0x01;

    public static string? Read(string path)
    {
        try
        {
            return Parse(File.ReadAllBytes(path));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    public static string? Parse(byte[] data)
    {
        if (data.Length < HeaderSize + 4 || BitConverter.ToUInt32(data, 0) != HeaderSize)
            return null;

        var flags = BitConverter.ToUInt32(data, 0x14);
        var offset = HeaderSize;

        if ((flags & HasLinkTargetIdList) != 0)
        {
            if (offset + 2 > data.Length)
                return null;
            offset += 2 + BitConverter.ToUInt16(data, offset);
        }

        if ((flags & HasLinkInfo) == 0 || offset + 28 > data.Length)
            return null;

        var info = offset;
        var infoSize = BitConverter.ToInt32(data, info);
        var headerSize = BitConverter.ToInt32(data, info + 4);
        var infoFlags = BitConverter.ToUInt32(data, info + 8);
        if ((infoFlags & VolumeIdAndLocalBasePath) == 0 || info + infoSize > data.Length)
            return null;

        // The Unicode path, when the header is long enough to have one, otherwise the ANSI one.
        if (headerSize >= 0x24 && info + 0x20 <= data.Length)
        {
            var unicode = BitConverter.ToInt32(data, info + 0x1C);
            if (unicode > 0 && info + unicode < data.Length)
            {
                var start = info + unicode;
                var end = start;
                while (end + 1 < data.Length && (data[end] != 0 || data[end + 1] != 0))
                    end += 2;
                return Clean(Encoding.Unicode.GetString(data, start, end - start));
            }
        }

        var ansi = BitConverter.ToInt32(data, info + 16);
        if (ansi <= 0 || info + ansi >= data.Length)
            return null;
        var from = info + ansi;
        var to = Array.IndexOf(data, (byte)0, from);
        return Clean(Encoding.Latin1.GetString(data, from, (to < 0 ? data.Length : to) - from));
    }

    private static string? Clean(string path) => path.Length > 2 && path[1] == ':' ? path : null;
}
