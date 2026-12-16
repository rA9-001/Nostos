namespace Nostos.Core.SystemCheck;

/// <summary>One app's use of the camera, microphone or location, as Windows recorded it.</summary>
/// <param name="App">The app's name: a Store app's name, or a program's file name.</param>
/// <param name="LastUsedUtc">When it last started using it; null when never.</param>
/// <param name="InUse">True while it is using it now.</param>
public sealed record AppAccess(string App, DateTime? LastUsedUtc, bool InUse);

/// <summary>
/// What the Privacy page judges. Null always means "could not be read", never "off".
/// </summary>
/// <param name="DiagnosticLevel">0 security (Enterprise only), 1 required, 3 optional.</param>
public sealed record PrivacyFacts(
    IReadOnlyList<AppAccess>? Camera = null,
    IReadOnlyList<AppAccess>? Microphone = null,
    IReadOnlyList<AppAccess>? Location = null,
    bool? AdvertisingIdOn = null,
    bool? ActivityHistoryOn = null,
    int? DiagnosticLevel = null,
    bool? TailoredExperiencesOn = null,
    bool? SuggestionsOn = null,
    bool? OnlineSpeechOn = null,
    bool? TypingDataOn = null,
    bool? WebsiteLanguageOn = null,
    bool? FeedbackRequestsOn = null);

/// <summary>
/// The rules behind the Privacy page, the same shape as <see cref="SecurityChecks"/>.
///
/// Two kinds of line. Who has used the camera, microphone and location, from the record Windows
/// itself keeps for Settings: information, never a judgement, except that something using one
/// right now is worth a look. And the settings that send Windows' record of you to Microsoft or
/// hand it to apps and websites: each one that is on is a choice to consider, with the tweak that
/// turns it off, so the change is recorded and can be undone.
/// </summary>
public static class PrivacyChecks
{
    /// <summary>How far back "recently" reaches for the camera, microphone and location.</summary>
    public const int RecentDays = 30;

    public static readonly string[] Ids =
    [
        "privacy.camera",
        "privacy.microphone",
        "privacy.location",
        "privacy.diagnostics",
        "privacy.tailored",
        "privacy.advertising",
        "privacy.activity",
        "privacy.suggestions",
        "privacy.speech",
        "privacy.typing",
        "privacy.language",
        "privacy.feedback",
    ];

    public static IReadOnlyList<CheckResult> Evaluate(SystemFacts facts, DateOnly today)
    {
        var p = facts.Privacy ?? new PrivacyFacts();
        var since = today.AddDays(-RecentDays).ToDateTime(TimeOnly.MinValue, DateTimeKind.Utc);

        CheckResult[] results =
        [
            Access("privacy.camera", p.Camera, since, "ms-settings:privacy-webcam"),
            Access("privacy.microphone", p.Microphone, since, "ms-settings:privacy-microphone"),
            Access("privacy.location", p.Location, since, "ms-settings:privacy-location"),
            Diagnostics(p.DiagnosticLevel),
            Sharing("privacy.tailored", p.TailoredExperiencesOn, "privacy.tailored-experiences-off"),
            Sharing("privacy.advertising", p.AdvertisingIdOn, "privacy.advertising-id-off"),
            Sharing("privacy.activity", p.ActivityHistoryOn, "privacy.activity-history-off"),
            Sharing("privacy.suggestions", p.SuggestionsOn, "shell.suggestions-off"),
            Sharing("privacy.speech", p.OnlineSpeechOn, "privacy.online-speech-off"),
            Sharing("privacy.typing", p.TypingDataOn, "privacy.typing-data-off"),
            Sharing("privacy.language", p.WebsiteLanguageOn, "privacy.website-language-off"),
            Sharing("privacy.feedback", p.FeedbackRequestsOn, "privacy.feedback-requests-off"),
        ];

        return [.. results.OrderBy(r => r.Status)];
    }

    private static CheckResult Unknown(string id) => new(id, CheckStatus.Unknown, SystemChecks.Unreadable, []);

    /// <summary>
    /// Who used it recently. Args: how many apps, their names (most recent first), when the most
    /// recent one last did, as a local time.
    /// </summary>
    private static CheckResult Access(string id, IReadOnlyList<AppAccess>? apps, DateTime since, string settings)
    {
        if (apps is null)
            return Unknown(id);

        var action = new CheckAction(CheckActionKind.OpenSettings, settings, "check.action.privacysettings");
        var now = apps.Where(a => a.InUse).Select(a => a.App).Distinct().ToList();
        if (now.Count > 0)
            return new CheckResult(id, CheckStatus.Consider, "now", [now.Count, string.Join(", ", now), ""], action);

        var recent = apps
            .Where(a => a.LastUsedUtc >= since)
            .OrderByDescending(a => a.LastUsedUtc)
            .ToList();
        if (recent.Count == 0)
            return new CheckResult(id, CheckStatus.Good, "none", [0, "", ""], action);

        var names = recent.Select(a => a.App).Distinct().ToList();
        return new CheckResult(id, CheckStatus.Good, "used",
            [names.Count, string.Join(", ", names.Take(6)) + (names.Count > 6 ? $" +{names.Count - 6}" : ""), recent[0].LastUsedUtc!.Value.ToLocalTime()], action);
    }

    /// <summary>Optional diagnostic data is the setting that sends the most; required is the floor on Home and Pro.</summary>
    private static CheckResult Diagnostics(int? level)
    {
        const string id = "privacy.diagnostics";
        var tweak = new CheckAction(CheckActionKind.ShowTweak, "privacy.telemetry-policy", "check.action.turnoff");
        return level switch
        {
            null => Unknown(id),
            >= 2 => new CheckResult(id, CheckStatus.Consider, "optional", [], tweak),
            _ => new CheckResult(id, CheckStatus.Good, "required", []),
        };
    }

    /// <summary>Something that shares what you do: worth considering when on, fine when off.</summary>
    private static CheckResult Sharing(string id, bool? on, string tweak) => on switch
    {
        null => Unknown(id),
        false => new CheckResult(id, CheckStatus.Good, "off", []),
        true => new CheckResult(id, CheckStatus.Consider, "on", [],
            new CheckAction(CheckActionKind.ShowTweak, tweak, "check.action.turnoff")),
    };
}
