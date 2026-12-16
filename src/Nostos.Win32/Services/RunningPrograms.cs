using System.Diagnostics;
using Nostos.Win32.Interop;

namespace Nostos.Win32.Services;

/// <summary>A program running right now: when its first copy started (when Windows says) and what all its copies use.</summary>
public sealed record RunningProgram(string Path, DateTime? StartUtc, long MemoryBytes, int Processes);

/// <summary>
/// What is running, by full path where Windows would say and by file name where it would not.
///
/// Processes owned by the system (services, mostly) will not give an ordinary account their path
/// or start time, but their name and memory are in the same snapshot as everything else. A
/// service's file name is distinctive enough to find it by, so those are kept by name, without a
/// start time rather than with a guessed one.
/// </summary>
public sealed record RunningSnapshot(
    IReadOnlyDictionary<string, RunningProgram> ByPath,
    IReadOnlyDictionary<string, RunningProgram> ByName)
{
    public static readonly RunningSnapshot Empty = new(
        new Dictionary<string, RunningProgram>(), new Dictionary<string, RunningProgram>());

    public RunningProgram? Find(string? executable)
        => string.IsNullOrEmpty(executable)
            ? null
            : ByPath.GetValueOrDefault(executable)
              ?? ByName.GetValueOrDefault(System.IO.Path.GetFileNameWithoutExtension(executable));
}

/// <summary>
/// What is running now, by executable, so the startup list can say what each entry actually costs.
///
/// <para>The memory comes from the same system snapshot Task Manager reads, which needs no access
/// to the process at all. The path and start time need a handle, opened with the least access
/// there is (query-limited), which Windows grants for nearly everything an account can see; a
/// process it refuses is simply left out rather than guessed at.</para>
///
/// <para>Copies are added together: Discord or Steam run as a handful of processes from one file,
/// and the cost of having it start with Windows is all of them.</para>
/// </summary>
public static class RunningPrograms
{
    public static RunningSnapshot Snapshot()
    {
        var found = new Dictionary<string, RunningProgram>(StringComparer.OrdinalIgnoreCase);
        var byName = new Dictionary<string, RunningProgram>(StringComparer.OrdinalIgnoreCase);
        Process[] processes;
        try
        {
            processes = Process.GetProcesses();
        }
        catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception)
        {
            return RunningSnapshot.Empty;
        }

        foreach (var process in processes)
        {
            using (process)
            {
                long memory;
                int id;
                string name;
                try
                {
                    id = process.Id;
                    memory = process.WorkingSet64;
                    name = process.ProcessName;
                }
                catch (Exception e) when (e is InvalidOperationException or NotSupportedException)
                {
                    continue;
                }

                if (id is 0 or 4)
                    continue;

                var (path, start) = Describe((uint)id);
                if (path is null)
                {
                    byName[name] = byName.TryGetValue(name, out var same)
                        ? same with { MemoryBytes = same.MemoryBytes + memory, Processes = same.Processes + 1 }
                        : new RunningProgram(name, null, memory, 1);
                    continue;
                }

                found[path] = found.TryGetValue(path, out var known)
                    ? known with
                    {
                        StartUtc = start < known.StartUtc ? start : known.StartUtc,
                        MemoryBytes = known.MemoryBytes + memory,
                        Processes = known.Processes + 1,
                    }
                    : new RunningProgram(path, start, memory, 1);
            }
        }

        return new RunningSnapshot(found, byName);
    }

    private static (string? Path, DateTime Start) Describe(uint id)
    {
        var handle = NativeMethods.OpenProcess(NativeMethods.ProcessAccess.QueryLimitedInformation, false, id);
        if (handle == IntPtr.Zero)
            return (null, default);

        try
        {
            var buffer = new char[1024];
            var size = (uint)buffer.Length;
            if (!NativeMethods.QueryFullProcessImageName(handle, 0, buffer, ref size))
                return (null, default);

            if (!NativeMethods.GetProcessTimes(handle, out var created, out _, out _, out _))
                return (null, default);

            return (new string(buffer, 0, (int)size), DateTime.FromFileTimeUtc(created));
        }
        finally
        {
            NativeMethods.CloseHandle(handle);
        }
    }
}
