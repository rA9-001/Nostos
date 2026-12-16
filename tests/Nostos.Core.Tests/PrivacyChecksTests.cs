using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;

namespace Nostos.Core.Tests;

/// <summary>The rules behind the Privacy page, over PCs that do not exist.</summary>
public sealed class PrivacyChecksTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static readonly DateOnly Today = new(2026, 12, 16);
    private static readonly DateTime Recently = new(2026, 12, 8, 20, 27, 0, DateTimeKind.Utc);

    private static readonly PrivacyFacts Private = new(
        Camera: [], Microphone: [], Location: [],
        AdvertisingIdOn: false, ActivityHistoryOn: false, DiagnosticLevel: 1, TailoredExperiencesOn: false,
        SuggestionsOn: false, OnlineSpeechOn: false, TypingDataOn: false, WebsiteLanguageOn: false, FeedbackRequestsOn: false);

    private static readonly PrivacyFacts Sharing = new(
        Camera: [new AppAccess("Discord", Recently, InUse: true)],
        Microphone: [new AppAccess("OBS Studio", Recently, false), new AppAccess("Discord", Recently.AddDays(-1), false), new AppAccess("Old", Recently.AddDays(-90), false)],
        Location: [],
        AdvertisingIdOn: true, ActivityHistoryOn: true, DiagnosticLevel: 3, TailoredExperiencesOn: true,
        SuggestionsOn: true, OnlineSpeechOn: true, TypingDataOn: true, WebsiteLanguageOn: true, FeedbackRequestsOn: true);

    private static IReadOnlyList<CheckResult> Check(PrivacyFacts facts) => PrivacyChecks.Evaluate(new SystemFacts(Privacy: facts), Today);

    [Fact]
    public void A_private_pc_is_fine_everywhere_and_every_check_answers()
    {
        var results = Check(Private);
        Assert.All(results, r => Assert.Equal(CheckStatus.Good, r.Status));
        Assert.Equal(PrivacyChecks.Ids.Order(), results.Select(r => r.Id).Order());
    }

    [Fact]
    public void Each_sharing_setting_that_is_on_offers_the_tweak_that_turns_it_off()
    {
        var results = Check(Sharing).Where(r => r.Id is not ("privacy.camera" or "privacy.microphone" or "privacy.location")).ToList();
        Assert.All(results, r =>
        {
            Assert.Equal(CheckStatus.Consider, r.Status);
            Assert.Equal(CheckActionKind.ShowTweak, r.Action!.Kind);
            Assert.Equal("check.action.turnoff", r.Action.LabelKey);
        });
    }

    [Fact]
    public void Recent_use_is_information_and_use_right_now_is_worth_a_look()
    {
        var results = Check(Sharing);
        var camera = results.Single(r => r.Id == "privacy.camera");
        var microphone = results.Single(r => r.Id == "privacy.microphone");

        Assert.Equal(("now", CheckStatus.Consider), (camera.Outcome, camera.Status));
        Assert.Equal("Discord", camera.Args[1]);
        Assert.Equal(("used", CheckStatus.Good), (microphone.Outcome, microphone.Status));
        Assert.Equal(2, microphone.Args[0]);
        Assert.Equal("OBS Studio, Discord", microphone.Args[1]);
        Assert.Equal("none", results.Single(r => r.Id == "privacy.location").Outcome);
    }

    [Fact]
    public void What_could_not_be_read_is_unknown_and_never_fine()
        => Assert.All(PrivacyChecks.Evaluate(new SystemFacts(), Today), r => Assert.Equal(CheckStatus.Unknown, r.Status));

    [Theory]
    [InlineData(Language.English)]
    [InlineData(Language.German)]
    public void Every_outcome_reads_as_a_finished_sentence_and_says_what_to_do(Language language)
    {
        Strings.Language = language;
        foreach (var result in Check(Private).Concat(Check(Sharing)))
        {
            foreach (var key in new[] { result.TitleKey, result.WhyKey, result.FindingKey })
            {
                var text = Strings.Format(key, [.. result.Args]);
                Assert.NotEqual(key, text);
                Assert.DoesNotContain("{", text, StringComparison.Ordinal);
            }

            if (result.Status is CheckStatus.Consider)
                Assert.NotEqual("", Strings.GetOr(result.FixKey, ""));
            if (result.Action is { Kind: CheckActionKind.OpenSettings } action)
                Assert.Contains(action.Target, SystemChecks.AllowedSettings);
        }
    }
}
