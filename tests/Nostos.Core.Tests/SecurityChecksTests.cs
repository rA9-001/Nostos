using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Xunit;

namespace Nostos.Core.Tests;

/// <summary>
/// The Security page's rules, against PCs that do not exist. Two things matter more than the
/// rest: something that could not be read is never reported as fine, and no finding ever
/// suggests turning a protection off.
/// </summary>
public sealed class SecurityChecksTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static readonly DateOnly Today = new(2026, 12, 14);

    private static readonly SecurityFacts Locked = new(
        AntivirusOk: true, FirewallOk: true, AccountControlOn: true, AccountControlSilent: false,
        SecureBootOn: true, TpmVersion: 2, SystemDriveEncrypted: true, RemoteDesktopOn: false,
        AutomaticSignIn: false, CredentialProtectionOn: true);

    private static readonly SecurityFacts Open = new(
        AntivirusOk: false, FirewallOk: false, AccountControlOn: false, AccountControlSilent: false,
        SecureBootOn: false, TpmVersion: 0, SystemDriveEncrypted: false, RemoteDesktopOn: true,
        AutomaticSignIn: true, CredentialProtectionOn: false);

    private static SystemFacts Pc(SecurityFacts? security, bool laptop = false, bool? integrity = true) => new(
        Power: new PowerFacts(Guid.Empty, "Balanced", laptop, false),
        Windows: new WindowsFacts(true, false, true, integrity, 26200),
        Security: security);

    private static CheckResult Only(SystemFacts facts, string id)
        => Assert.Single(SecurityChecks.Evaluate(facts, Today), r => r.Id == id);

    [Fact]
    public void A_well_protected_pc_has_nothing_to_fix_and_every_check_answers()
    {
        var results = SecurityChecks.Evaluate(Pc(Locked), Today);

        Assert.All(results, r => Assert.Equal(CheckStatus.Good, r.Status));
        Assert.Equal(SecurityChecks.Ids, results.Select(r => r.Id));
    }

    [Fact]
    public void What_could_not_be_read_is_unknown_and_never_fine()
    {
        foreach (var facts in new[] { new SystemFacts(), Pc(null, integrity: null), Pc(new SecurityFacts(), integrity: null) })
            Assert.All(SecurityChecks.Evaluate(facts, Today), r => Assert.Equal(CheckStatus.Unknown, r.Status));
    }

    [Fact]
    public void No_antivirus_firewall_or_account_control_is_a_problem()
    {
        var problems = SecurityChecks.Evaluate(Pc(Open, integrity: false), Today)
            .TakeWhile(r => r.Status == CheckStatus.Problem).Select(r => r.Id);

        Assert.Equal(["security.antivirus", "security.firewall", "security.uac"], problems);
    }

    [Fact]
    public void Account_control_that_never_asks_is_as_bad_as_none()
    {
        var result = Only(Pc(Locked with { AccountControlSilent = true }), "security.uac");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("silent", result.Outcome);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_unencrypted_drive_is_mentioned_and_never_held_against_the_pc(bool laptop)
        => Assert.Equal(CheckStatus.Good, Only(Pc(Locked with { SystemDriveEncrypted = false }, laptop), "security.encryption").Status);

    [Fact]
    public void Memory_integrity_is_fine_when_on_and_nothing_here_asks_for_it_to_be_off()
    {
        Assert.Equal(CheckStatus.Good, Only(Pc(Locked), "security.memoryintegrity").Status);
        Assert.Equal(CheckStatus.Consider, Only(Pc(Locked, integrity: false), "security.memoryintegrity").Status);

        // It used to be listed on the performance page as something to reconsider.
        Assert.DoesNotContain(SystemChecks.Ids, id => id.Contains("integrity", StringComparison.Ordinal));
    }

    private static List<CheckResult> AllOutcomes() =>
    [
        .. SecurityChecks.Evaluate(Pc(Locked), Today),
        .. SecurityChecks.Evaluate(Pc(Open, integrity: false), Today),
        .. SecurityChecks.Evaluate(Pc(Locked with { AccountControlSilent = true, TpmVersion = 1 }), Today),
        .. SecurityChecks.Evaluate(new SystemFacts(), Today),
    ];

    [Theory]
    [InlineData(Language.English)]
    [InlineData(Language.German)]
    public void Every_outcome_has_its_sentence_and_whatever_is_not_fine_says_what_to_do(Language language)
    {
        Strings.Language = language;

        foreach (var result in AllOutcomes())
        {
            Assert.All(new[] { result.TitleKey, result.WhyKey, result.FindingKey }, key => Assert.NotEqual(key, Strings.Get(key)));
            if (result.Status is CheckStatus.Problem or CheckStatus.Consider)
                Assert.NotEqual("", Strings.GetOr(result.FixKey, ""));
        }
    }

    [Fact]
    public void Every_button_opens_something_the_page_is_allowed_to_open()
    {
        foreach (var action in AllOutcomes().Select(r => r.Action).OfType<CheckAction>())
        {
            Assert.NotEqual(action.LabelKey, Strings.Get(action.LabelKey));
            if (action.Kind == CheckActionKind.OpenSettings)
                Assert.Contains(action.Target, SystemChecks.AllowedSettings);
            else
                Assert.Equal(CheckActionKind.ShowTweak, action.Kind);
        }
    }
}
