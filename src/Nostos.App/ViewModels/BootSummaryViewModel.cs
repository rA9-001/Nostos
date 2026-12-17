using System.Globalization;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Services;

namespace Nostos.App.ViewModels;

/// <summary>
/// The card at the top of the Startup tab: how the last start of Windows went, in the three parts
/// a person can do something about.
///
/// <list type="bullet">
/// <item>The firmware's own start, before Windows. Set in the PC's BIOS, not in Windows; worth
/// knowing because it is often the largest part and nothing on this tab changes it.</item>
/// <item>Windows from its start to sign-in, which includes however long the sign-in screen
/// waited. Said in so many words rather than estimated away.</item>
/// <item>What started after sign-in: the entries below that are running, their memory, and when
/// the last of them started. This is the part the switches below change.</item>
/// </list>
/// </summary>
public sealed class BootSummaryViewModel : ObservableObject
{
    /// <summary>A sign-in later than this after Windows started is someone who walked away, not a slow PC.</summary>
    private static readonly TimeSpan Plausible = TimeSpan.FromMinutes(5);

    private BootTimeline _timeline = new([], null);
    private IReadOnlyList<StartupItemViewModel> _rows = [];

    private StartupTrend? _trend;

    /// <summary>The new readings; <paramref name="trend"/> left out keeps the one already shown.</summary>
    public void Update(BootTimeline timeline, IReadOnlyList<StartupItemViewModel> rows, StartupTrend? trend = null)
    {
        _timeline = timeline;
        _rows = rows;
        _trend = trend ?? _trend;
        Raise(null);
    }

    // ------------------------------------------------------------------ over time

    /// <summary>Height of the tallest bar in the chart, in pixels.</summary>
    public const double ChartHeight = 44;

    /// <summary>The chart needs a few starts before it shows anything worth comparing.</summary>
    public bool HasTrend => _trend is { Points.Count: >= 3 };

    /// <summary>One bar per start, oldest on the left, scaled to the slowest; the figure and date on its tooltip.</summary>
    public IReadOnlyList<StartupBar> TrendBars
    {
        get
        {
            if (_trend is not { } t || t.Points.Count == 0)
                return [];
            var top = t.Points.Max(p => p.Seconds);
            return [.. t.Points.Select(p => new StartupBar(
                Math.Max(3, ChartHeight * p.Seconds / top),
                Strings.Format("boot.trend.bar", p.StartUtc.ToLocalTime().ToString("g", CultureInfo.CurrentCulture), Seconds(p.Seconds))))];
        }
    }

    /// <summary>What the bars measure, and over how many starts.</summary>
    public string TrendHeading => _trend is { } t
        ? Strings.Format(t.UsesReady ? "boot.trend.ready" : "boot.trend.signin", t.Points.Count)
        : "";

    public string TrendNote => _trend is { UsesReady: true } ? Strings.Get("boot.trend.ready.note") : Strings.Get("boot.trend.signin.note");

    /// <summary>This week against the four before it, and what was added since, when that is known.</summary>
    public string TrendText
    {
        get
        {
            if (_trend is not { ThisWeek: { } now } t)
                return "";
            var text = t.Before is not { } then
                ? Strings.Format("boot.trend.week", Seconds(now))
                : t.Slower ? Strings.Format("boot.trend.slower", Seconds(now), Seconds(now - then))
                : t.Faster ? Strings.Format("boot.trend.faster", Seconds(now), Seconds(then - now))
                : Strings.Format("boot.trend.same", Seconds(now));
            if (t.Slower && t.NewPrograms.Count > 0)
                text += " " + Strings.Format("boot.trend.new", string.Join(", ", t.NewPrograms));
            return text;
        }
    }

    public bool HasTrendText => TrendText.Length > 0;

    /// <summary>What the last change to startup did, when it measurably helped.</summary>
    public string ProofText => _trend?.Proof is { } p
        ? Strings.Format("boot.proof", string.Join(", ", p.Removed),
            p.ChangedUtc.ToLocalTime().ToString("d", CultureInfo.CurrentCulture),
            Seconds(p.Before - p.After), Seconds(p.Before), Seconds(p.After))
        : "";

    public bool HasProof => ProofText.Length > 0;

    /// <summary>Slower is worth a second look; the sentence is drawn in the warning colour's dot only, never the text.</summary>
    public bool TrendSlower => _trend?.Slower == true;

    public bool HasBoot => _timeline.Last is not null;

    public string LastStartText => _timeline.Last is { } last
        ? Strings.Format("boot.last", last.WindowsStartUtc.ToLocalTime().ToString("g", CultureInfo.CurrentCulture),
            Strings.Get(last.Kind switch
            {
                BootKind.FastStartup => "boot.kind.fast",
                BootKind.Resume => "boot.kind.resume",
                _ => "boot.kind.full",
            }))
        : "";

    public bool WasFastStartup => _timeline.Last?.Kind == BootKind.FastStartup;

    public bool HasFirmware => _timeline.FirmwareSeconds is > 0 && _timeline.Last?.Kind != BootKind.Resume;

    public string FirmwareText => Seconds(_timeline.FirmwareSeconds ?? 0);

    public bool HasSignIn => _timeline.Last?.ToSignIn is { } t && t > TimeSpan.Zero && t < Plausible;

    public string SignInText => HasSignIn ? Seconds(_timeline.Last!.ToSignIn!.Value.TotalSeconds) : "";

    private IEnumerable<StartupItemViewModel> Running => _rows.Where(r => r.IsEnabled && r.Running is not null);

    public string ProgramsText => Strings.Format("boot.programs.value", Running.Count());

    /// <summary>"9 running · 316 MB", for the compact card; the rest is on its tooltip.</summary>
    public string ProgramsShort => Running.Any()
        ? $"{ProgramsText} · {StartupItemViewModel.Memory(Running.Sum(r => r.Running!.MemoryBytes))}"
        : ProgramsText;

    /// <summary>The usual time to sign-in, as one figure.</summary>
    public string AverageValue => SignInTimes() is { Count: >= 2 } times ? Seconds(times.Average()) : "";

    public string ProgramsDetail
    {
        get
        {
            var running = Running.ToList();
            if (running.Count == 0)
                return Strings.Get("boot.programs.none");

            var memory = StartupItemViewModel.Memory(running.Sum(r => r.Running!.MemoryBytes));
            var latest = running
                .Select(r => r.SecondsAfterSignIn)
                .Where(s => s is >= 0)
                .Max();
            return latest is { } seconds
                ? Strings.Format("boot.programs.detail", memory, Seconds(seconds))
                : Strings.Format("boot.programs.memory", memory);
        }
    }

    /// <summary>The usual time to sign-in, so one slow morning can be told from a slow PC.</summary>
    public string AverageText
    {
        get
        {
            var times = SignInTimes();
            return times.Count < 2
                ? ""
                : Strings.Format("boot.average", times.Count, Seconds(times.Average()), Seconds(times.Min()));
        }
    }

    public bool HasAverage => AverageText.Length > 0;

    private List<double> SignInTimes() => [.. _timeline.Boots
        .Select(b => b.ToSignIn)
        .Where(t => t is { } v && v > TimeSpan.Zero && v < Plausible)
        .Select(t => t!.Value.TotalSeconds)];

    public static string Seconds(double seconds)
        => string.Create(CultureInfo.CurrentCulture, $"{seconds:0.0} s");

    public void RefreshText() => Raise(null);
}

/// <summary>One start in the chart on the Startup tab.</summary>
public sealed record StartupBar(double Height, string Tip);
