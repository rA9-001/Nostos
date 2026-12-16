using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Network;

namespace Nostos.Tweaks.Native;

/// <summary>
/// One of Windows' global TCP settings, put back to what Windows itself would choose.
///
/// These are the settings SG TCP Optimizer and the old tuning guides change, in the direction
/// they change them in reverse: a receive window limited "for stability", receive-side scaling
/// off, a congestion provider picked for Windows 7. Each one caps speed on a modern line, so the
/// tweak is the Windows default, and the revert is whatever was there before -- read at apply
/// time and kept in the journal, because netsh keeps no history of its own.
///
/// Set through netsh, Windows' own tool for them: the values live in the network store, not in
/// registry values a program could write directly.
/// </summary>
public sealed class TcpGlobalTweak : ITweak
{
    private readonly Func<TcpStackFacts, string?> _read;
    private readonly Action<string> _set;
    private readonly string _target;

    private TcpGlobalTweak(TweakMetadata metadata, Func<TcpStackFacts, string?> read, Action<string> set, string target)
    {
        Metadata = metadata;
        _read = read;
        _set = set;
        _target = target;
    }

    public TweakMetadata Metadata { get; }

    private static TweakMetadata Meta(string id, string title, string summary, string[] tags) => new()
    {
        Id = id,
        Title = title,
        Summary = summary,
        Category = TweakCategories.Ping,
        Scope = TweakScope.Machine,
        Lifetime = TweakLifetime.Persistent,
        Risk = Risk.Safe,
        Evidence = Evidence.Plausible,
        // New connections pick it up straight away; nothing needs restarting.
        RequiresReboot = false,
        RequiresElevation = true,
        Tags = ["network", "tcp", .. tags],
    };

    public static TcpGlobalTweak AutoTuning() => new(
        Meta("network.tcp-autotuning-normal",
            "Let Windows size the TCP receive window",
            "Receive window auto-tuning lets one download grow its window to fill a fast line. Old tuning guides set it to restricted or disabled, which caps a single download at a fraction of the line on anything faster than a few dozen megabits. Normal is Windows' own setting.",
            ["autotuning", "speed"]),
        t => t.AutoTuning,
        TcpStack.SetAutoTuning,
        "normal");

    public static TcpGlobalTweak Rss() => new(
        Meta("network.rss-on",
            "Spread incoming network traffic over several cores",
            "Receive-side scaling lets the network card hand incoming packets to more than one processor core. Off, one core does it all, and on a fast line that core becomes the limit. On is Windows' own setting.",
            ["rss", "cpu"]),
        t => t.Rss switch { true => "enabled", false => "disabled", _ => null },
        value => TcpStack.SetRss(value == "enabled"),
        "enabled");

    public static TcpGlobalTweak Congestion() => new(
        Meta("network.congestion-cubic",
            "Use CUBIC for internet connections",
            "How TCP slows down when the line is full. CUBIC has been Windows' choice for a PC since Windows 10. CTCP and NewReno are what older tools set; BBR2 is experimental in Windows and has known problems on some builds.",
            ["congestion", "cubic"]),
        t => t.CongestionProvider,
        TcpStack.SetCongestion,
        "cubic");

    private string? Current()
    {
        TcpStack.Invalidate();
        return _read(TcpStack.Read());
    }

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(_read(TcpStack.Read()) is null
            ? Applicability.No("notapplicable.netsh", "Windows did not report this TCP setting")
            : Applicability.Applicable);

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        var current = _read(TcpStack.Read());
        return Task.FromResult(current is null
            ? TweakState.Unknown("Windows did not report this TCP setting")
            : new TweakState(IsTarget(current), $"set to {current}"));
    }

    // "default" on the congestion provider means CUBIC on a PC, so it already counts.
    private bool IsTarget(string current)
        => current == _target || (_target == "cubic" && current == "default");

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject { ["previous"] = Current() }));

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        _set(_target);
        context.Log.Debug($"{Metadata.Id}: set to {_target}");
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        var previous = snapshot.Data["previous"]?.GetValue<string>();
        if (previous is null || !IsKeyword(previous))
            throw new InvalidDataException($"{Metadata.Id}: snapshot has no previous value to put back.");

        _set(previous);
        return Task.CompletedTask;
    }

    /// <summary>A journal is data; only a plain netsh keyword goes back on its command line.</summary>
    private static bool IsKeyword(string value) => value.Length is > 0 and < 24 && value.All(char.IsAsciiLetterOrDigit);

    public Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(Current() is { } current && IsTarget(current));
}
