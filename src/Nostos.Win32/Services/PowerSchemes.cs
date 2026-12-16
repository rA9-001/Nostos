using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using Nostos.Win32.Interop;

namespace Nostos.Win32.Services;

/// <summary>Reads, activates and unhides Windows power schemes through powrprof, not powercfg.exe.</summary>
public static class PowerSchemes
{
    private const uint ErrorSuccess = 0;
    private const uint ErrorFileNotFound = 2;

    public static readonly Guid Balanced = new("381b4222-f694-41f0-9685-ff5bb260df2e");
    public static readonly Guid HighPerformance = new("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
    public static readonly Guid PowerSaver = new("a1841308-3541-4fab-bc81-f71556f20b4a");

    /// <summary>
    /// Ships hidden on desktop SKUs since 1803. It is High Performance with core parking and
    /// latency-tolerance idling turned off; on battery-powered machines it is a straight
    /// battery-life loss, which is why the tweak that uses it refuses to run on one.
    /// </summary>
    public static readonly Guid UltimatePerformance = new("e9a42b02-d5df-448d-aa00-03f14749eb61");

    public static Guid GetActive()
    {
        var rc = NativeMethods.PowerGetActiveScheme(IntPtr.Zero, out var pointer);
        if (rc != ErrorSuccess)
            throw new Win32Exception((int)rc, "PowerGetActiveScheme failed.");
        try
        {
            return Marshal.PtrToStructure<Guid>(pointer);
        }
        finally
        {
            NativeMethods.LocalFree(pointer);
        }
    }

    public static void SetActive(Guid scheme)
    {
        var rc = NativeMethods.PowerSetActiveScheme(IntPtr.Zero, scheme);
        if (rc != ErrorSuccess)
            throw new Win32Exception((int)rc, $"PowerSetActiveScheme({scheme}) failed.");
    }

    /// <summary>
    /// Every scheme that can be activated.
    ///
    /// The only honest answer to "is it there". Windows gives out the name of a scheme it ships as
    /// a template whether or not the machine has it, so asking for the name said yes to a scheme
    /// that PowerSetActiveScheme then refused.
    /// </summary>
    public static IReadOnlyList<Guid> List()
    {
        const uint accessScheme = 16;
        var schemes = new List<Guid>();

        for (uint index = 0; ; index++)
        {
            var size = (uint)Marshal.SizeOf<Guid>();
            if (NativeMethods.PowerEnumerate(IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, accessScheme, index, out var scheme, ref size) != ErrorSuccess)
                return schemes;

            schemes.Add(scheme);
        }
    }

    public static bool Exists(Guid scheme) => List().Contains(scheme);

    /// <summary>
    /// The machine's copies of a scheme Windows ships hidden: the template itself where it is
    /// there, and otherwise what `powercfg -duplicatescheme` made of it, which has a GUID of its own
    /// and is known only by carrying the template's name.
    /// </summary>
    public static IReadOnlyList<Guid> CopiesOf(Guid template) => CopiesOf(
        template,
        TryGetFriendlyName(template, out var name) ? name : null,
        [.. List().Select(scheme => (scheme, GetFriendlyName(scheme)))]);

    /// <summary>The same over given schemes, for a test to hold without a machine that has them.</summary>
    public static IReadOnlyList<Guid> CopiesOf(
        Guid template, string? templateName, IReadOnlyList<(Guid Scheme, string Name)> schemes) =>
    [
        .. schemes
            .Where(s => s.Scheme == template
                        || (!string.IsNullOrEmpty(templateName)
                            && string.Equals(s.Name, templateName, StringComparison.OrdinalIgnoreCase)))
            .OrderByDescending(s => s.Scheme == template)
            .Select(s => s.Scheme),
    ];

    /// <summary>Whether this Windows has the template to copy from. Some editions do not.</summary>
    public static bool HasTemplate(Guid template) => TryGetFriendlyName(template, out _);

    public static string GetFriendlyName(Guid scheme)
        => TryGetFriendlyName(scheme, out var name) ? name : scheme.ToString();

    private static bool TryGetFriendlyName(Guid scheme, out string name)
    {
        name = "";
        uint size = 0;
        var rc = NativeMethods.PowerReadFriendlyName(IntPtr.Zero, scheme, IntPtr.Zero, IntPtr.Zero, null, ref size);
        if (rc == ErrorFileNotFound || size == 0)
            return false;
        if (rc != ErrorSuccess)
            return false;

        var buffer = new byte[size];
        rc = NativeMethods.PowerReadFriendlyName(IntPtr.Zero, scheme, IntPtr.Zero, IntPtr.Zero, buffer, ref size);
        if (rc != ErrorSuccess)
            return false;

        name = Encoding.Unicode.GetString(buffer).TrimEnd('\0');
        return true;
    }

    /// <summary>
    /// Removes a scheme. Used to clean up a scheme we unhid, so reverting leaves no extra entry
    /// in the user's power menu. Fails if the scheme is currently active, so activate another first.
    /// </summary>
    public static void Delete(Guid scheme)
    {
        var rc = NativeMethods.PowerDeleteScheme(IntPtr.Zero, scheme);
        if (rc != ErrorSuccess && rc != ErrorFileNotFound)
            throw new Win32Exception((int)rc, $"PowerDeleteScheme({scheme}) failed.");
    }

    /// <summary>
    /// Makes a hidden scheme selectable, equivalent to `powercfg -duplicatescheme`, unless the
    /// machine already has a copy: a new one on every apply would fill the power menu.
    /// Returns the GUID that actually ended up on the machine, which is not always the
    /// template GUID, so callers must journal the returned value rather than assume.
    /// </summary>
    public static Guid EnsureAvailable(Guid template)
    {
        if (CopiesOf(template) is [var existing, ..])
            return existing;

        var destination = IntPtr.Zero;
        var rc = NativeMethods.PowerDuplicateScheme(IntPtr.Zero, template, ref destination);
        if (rc != ErrorSuccess)
            throw new Win32Exception((int)rc, $"PowerDuplicateScheme({template}) failed.");

        try
        {
            return Marshal.PtrToStructure<Guid>(destination);
        }
        finally
        {
            NativeMethods.LocalFree(destination);
        }
    }
}
