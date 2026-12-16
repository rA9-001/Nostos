using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Win32.SystemCheck;

namespace Nostos.Cli.Commands;

/// <summary>
/// <c>nos check</c>: the System check page, in a terminal. Reads this PC, changes nothing, needs
/// no privilege, and needs neither the engine nor the service, so it runs before either exists.
/// </summary>
public static class CheckCommands
{
    /// <summary><c>nos check</c>: what costs performance.</summary>
    public static int System(CommandLine commandLine) => Run(commandLine, "check.heading", SystemChecks.Evaluate);

    /// <summary><c>nos security</c>: how well the PC is protected.</summary>
    public static int Security(CommandLine commandLine) => Run(commandLine, "security.heading", SecurityChecks.Evaluate);

    private static int Run(
        CommandLine commandLine, string heading, Func<SystemFacts, DateOnly, IReadOnlyList<CheckResult>> evaluate)
    {
        // The finding sentences use "·" and "›", which the console's legacy code page mangles.
        Console.OutputEncoding = global::System.Text.Encoding.UTF8;

        var facts = SystemProbe.Read();
        var results = evaluate(facts, DateOnly.FromDateTime(DateTime.Now));
        var details = commandLine.Has("details");

        Console.WriteLine();
        Console.WriteLine($"{Ansi.Bold}{Strings.Get(heading)}{Ansi.Reset}");
        Console.WriteLine();

        foreach (var result in results)
        {
            var (colour, label) = result.Status switch
            {
                CheckStatus.Problem => (Ansi.Red, "FIX"),
                CheckStatus.Consider => (Ansi.Yellow, "CONSIDER"),
                CheckStatus.Good => (Ansi.Green, "fine"),
                _ => (Ansi.Dim, "unknown"),
            };

            var title = Strings.Get(result.TitleKey);
            var finding = Strings.Format(result.FindingKey, [.. result.Args]);
            Console.WriteLine($"  {colour}{label,-9}{Ansi.Reset} {Ansi.Bold}{title}{Ansi.Reset}");
            Console.WriteLine($"            {finding}");

            if (result.Status is CheckStatus.Problem or CheckStatus.Consider
                && Strings.GetOr(result.FixKey, "") is { Length: > 0 })
            {
                Console.WriteLine($"            {Ansi.Cyan}{Strings.Format(result.FixKey, [.. result.Args])}{Ansi.Reset}");
            }

            if (details)
                Console.WriteLine($"            {Ansi.Dim}{Strings.Get(result.WhyKey)}{Ansi.Reset}");

            Console.WriteLine();
        }

        var problems = results.Count(r => r.Status == CheckStatus.Problem);
        var consider = results.Count(r => r.Status == CheckStatus.Consider);
        var fine = results.Count(r => r.Status == CheckStatus.Good);
        Console.WriteLine(Strings.Format("check.summary", problems, consider, fine));
        if (!details)
            Console.WriteLine($"{Ansi.Dim}--details explains why each one matters.{Ansi.Reset}");

        return 0;
    }
}
