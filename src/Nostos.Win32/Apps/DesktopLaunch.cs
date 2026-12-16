using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

namespace Nostos.Win32.Apps;

/// <summary>
/// Starts a program with the rights the desktop has, from a program running as administrator.
///
/// The way Windows itself does it: the token of the shell, Explorer, is copied and the program is
/// started with that. Explorer runs with the signed-in user's ordinary rights, so the program does
/// too. Used to update programs installed for one account, which winget refuses to touch from a
/// program running as administrator.
/// </summary>
public static partial class DesktopLaunch
{
    private const uint ProcessQueryInformation = 0x0400;
    private const uint TokenDuplicate = 0x0002;
    private const uint MaximumAllowed = 0x02000000;
    private const int SecurityImpersonation = 2;
    private const int TokenPrimary = 1;
    private const uint CreateNoWindow = 0x08000000;
    private const uint CreateUnicodeEnvironment = 0x00000400;

    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfo
    {
        public int Cb;
        public IntPtr Reserved, Desktop, Title;
        public int X, Y, XSize, YSize, XCountChars, YCountChars, FillAttribute, Flags;
        public short ShowWindow, Reserved2;
        public IntPtr Reserved2Pointer, StdInput, StdOutput, StdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInformation
    {
        public IntPtr Process, Thread;
        public int ProcessId, ThreadId;
    }

    [LibraryImport("user32.dll")]
    private static partial IntPtr GetShellWindow();

    [LibraryImport("user32.dll")]
    private static partial uint GetWindowThreadProcessId(IntPtr window, out uint processId);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial IntPtr OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint processId);

    [LibraryImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);

    [LibraryImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DuplicateTokenEx(
        IntPtr token, uint access, IntPtr attributes, int level, int type, out IntPtr duplicate);

    [LibraryImport("advapi32.dll", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CreateProcessWithTokenW(
        IntPtr token, uint logonFlags, string application, char[] commandLine, uint creationFlags,
        IntPtr environment, string? directory, ref StartupInfo startup, out ProcessInformation information);

    [LibraryImport("userenv.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CreateEnvironmentBlock(out IntPtr environment, IntPtr token, [MarshalAs(UnmanagedType.Bool)] bool inherit);

    [LibraryImport("userenv.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DestroyEnvironmentBlock(IntPtr environment);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseHandle(IntPtr handle);

    /// <summary>Starts it, hidden, and returns its process id.</summary>
    /// <exception cref="Win32Exception">There is no desktop shell to borrow from, or Windows refused.</exception>
    public static int Start(string executable, IReadOnlyList<string> arguments)
    {
        var shell = GetShellWindow();
        if (shell == IntPtr.Zero || GetWindowThreadProcessId(shell, out var shellId) == 0)
            throw new Win32Exception("there is no desktop shell running");

        IntPtr process = IntPtr.Zero, token = IntPtr.Zero, primary = IntPtr.Zero, environment = IntPtr.Zero;
        try
        {
            process = OpenProcess(ProcessQueryInformation, false, shellId);
            if (process == IntPtr.Zero
                || !OpenProcessToken(process, TokenDuplicate, out token)
                || !DuplicateTokenEx(token, MaximumAllowed, IntPtr.Zero, SecurityImpersonation, TokenPrimary, out primary))
            {
                throw new Win32Exception(Marshal.GetLastPInvokeError());
            }

            // The user's own variables, Temp among them, rather than this process's.
            CreateEnvironmentBlock(out environment, primary, false);

            var startup = new StartupInfo { Cb = Marshal.SizeOf<StartupInfo>() };
            var line = (CommandLine(executable, arguments) + '\0').ToCharArray();
            if (!CreateProcessWithTokenW(primary, 0, executable, line, CreateNoWindow | CreateUnicodeEnvironment,
                    environment, Path.GetDirectoryName(executable), ref startup, out var started))
            {
                throw new Win32Exception(Marshal.GetLastPInvokeError());
            }

            CloseHandle(started.Thread);
            CloseHandle(started.Process);
            return started.ProcessId;
        }
        finally
        {
            if (environment != IntPtr.Zero)
                DestroyEnvironmentBlock(environment);
            foreach (var handle in new[] { primary, token, process })
            {
                if (handle != IntPtr.Zero)
                    CloseHandle(handle);
            }
        }
    }

    /// <summary>A command line Windows splits back into exactly these arguments.</summary>
    public static string CommandLine(string executable, IReadOnlyList<string> arguments)
    {
        var line = new StringBuilder(Quote(executable));
        foreach (var argument in arguments)
            line.Append(' ').Append(Quote(argument));
        return line.ToString();
    }

    private static string Quote(string argument)
    {
        if (argument.Length > 0 && !argument.Any(c => c is ' ' or '\t' or '"'))
            return argument;

        var quoted = new StringBuilder("\"");
        var slashes = 0;
        foreach (var c in argument)
        {
            if (c == '\\')
            {
                slashes++;
                continue;
            }

            quoted.Append('\\', c == '"' ? slashes * 2 + 1 : slashes).Append(c);
            slashes = 0;
        }

        return quoted.Append('\\', slashes * 2).Append('"').ToString();
    }
}
