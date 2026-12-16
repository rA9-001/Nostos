using Nostos.Core.SystemCheck;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>The Privacy page's "Turn off" buttons apply tweaks by id; every one has to exist.</summary>
public sealed class PrivacyTweaksTests
{
    [Fact]
    public void Every_turn_off_on_the_privacy_page_is_a_tweak_in_the_catalog()
    {
        var sharing = new PrivacyFacts(Camera: [], Microphone: [], Location: [],
            AdvertisingIdOn: true, ActivityHistoryOn: true, DiagnosticLevel: 3, TailoredExperiencesOn: true, SuggestionsOn: true,
            OnlineSpeechOn: true, TypingDataOn: true, WebsiteLanguageOn: true, FeedbackRequestsOn: true);
        var ids = CatalogFactory.CreateAll().Select(t => t.Metadata.Id).ToHashSet(StringComparer.Ordinal);

        var targets = PrivacyChecks.Evaluate(new SystemFacts(Privacy: sharing), new DateOnly(2026, 12, 16))
            .Select(r => r.Action).OfType<CheckAction>().Where(a => a.Kind == CheckActionKind.ShowTweak).Select(a => a.Target).ToList();

        Assert.Equal(9, targets.Count);
        Assert.All(targets, id => Assert.Contains(id, ids));
    }
}
