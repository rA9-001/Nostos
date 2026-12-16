namespace Nostos.Core.SystemCheck;

/// <summary>
/// How well this PC is protected, as Windows itself reports it. Null means "could not be read",
/// never "fine": on a security page the difference is the whole point.
/// </summary>
/// <param name="AntivirusOk">Windows Security Center's verdict on the antivirus, whoever made it.</param>
/// <param name="FirewallOk">The same for the firewall.</param>
/// <param name="AccountControlOn">User Account Control: false lets every program run as administrator.</param>
/// <param name="AccountControlSilent">True when UAC is on but set to never ask.</param>
/// <param name="TpmVersion">0 for no TPM, 1 for 1.2, 2 for 2.0.</param>
/// <param name="SystemDriveEncrypted">BitLocker or device encryption on the Windows drive.</param>
/// <param name="AutomaticSignIn">True when Windows signs in without asking for a password.</param>
/// <param name="CredentialProtectionOn">LSA protection: sign-in secrets kept from other programs.</param>
public sealed record SecurityFacts(
    bool? AntivirusOk = null,
    bool? FirewallOk = null,
    bool? AccountControlOn = null,
    bool? AccountControlSilent = null,
    bool? SecureBootOn = null,
    int? TpmVersion = null,
    bool? SystemDriveEncrypted = null,
    bool? RemoteDesktopOn = null,
    bool? AutomaticSignIn = null,
    bool? CredentialProtectionOn = null);

/// <summary>
/// The rules behind the Security page. The same shape as <see cref="SystemChecks"/> and for the
/// same reason: pure functions over facts, so each is tested against PCs that do not exist.
///
/// Nothing here turns a protection off, or suggests it. A finding is either a protection that is
/// off, or a way in that is open.
/// </summary>
public static class SecurityChecks
{
    /// <summary>The checks in the order they are listed within a status, most consequential first.</summary>
    public static readonly string[] Ids =
    [
        "security.antivirus",
        "security.firewall",
        "security.uac",
        "security.encryption",
        "security.secureboot",
        "security.tpm",
        "security.memoryintegrity",
        "security.lsa",
        "security.signin",
        "security.remotedesktop",
    ];

    public static IReadOnlyList<CheckResult> Evaluate(SystemFacts facts, DateOnly today)
    {
        var s = facts.Security ?? new SecurityFacts();

        CheckResult[] results =
        [
            Protection("security.antivirus", s.AntivirusOk, CheckStatus.Problem,
                Settings("windowsdefender://threat", "check.action.security")),
            Protection("security.firewall", s.FirewallOk, CheckStatus.Problem,
                Settings("windowsdefender://network", "check.action.security")),
            AccountControl(s),

            // Told, never flagged. It guards against one thing, somebody walking off with the drive,
            // and costs a recovery key that locks the owner out when it is lost. Somebody who wants
            // it knows; nagging everybody else made a well set up PC look like it was not.
            Protection("security.encryption", s.SystemDriveEncrypted, CheckStatus.Good, null),
            Protection("security.secureboot", s.SecureBootOn, CheckStatus.Consider, null),
            Tpm(s.TpmVersion),
            Protection("security.memoryintegrity", facts.Windows?.MemoryIntegrityOn, CheckStatus.Consider,
                Settings("windowsdefender://coreisolation", "check.action.coreisolation")),
            Protection("security.lsa", s.CredentialProtectionOn, CheckStatus.Consider,
                Tweak("security.lsa-protection")),
            Exposure("security.signin", s.AutomaticSignIn, null),
            Exposure("security.remotedesktop", s.RemoteDesktopOn, Tweak("security.remote-desktop-off")),
        ];

        // OrderBy is stable, so the order above survives within each status.
        return [.. results.OrderBy(r => r.Status)];
    }

    private static CheckAction Settings(string target, string label) => new(CheckActionKind.OpenSettings, target, label);

    private static CheckAction Tweak(string id) => new(CheckActionKind.ShowTweak, id, "check.action.tweak");

    private static CheckResult Unknown(string id) => new(id, CheckStatus.Unknown, SystemChecks.Unreadable, []);

    /// <summary>Something that should be on.</summary>
    private static CheckResult Protection(string id, bool? on, CheckStatus whenOff, CheckAction? action) => on switch
    {
        null => Unknown(id),
        true => new CheckResult(id, CheckStatus.Good, "on", []),
        false => new CheckResult(id, whenOff, "off", [], action),
    };

    /// <summary>Something that is better off unless it is used: a choice, so never a problem.</summary>
    private static CheckResult Exposure(string id, bool? on, CheckAction? action) => on switch
    {
        null => Unknown(id),
        false => new CheckResult(id, CheckStatus.Good, "off", []),
        true => new CheckResult(id, CheckStatus.Consider, "on", [], action),
    };

    private static CheckResult AccountControl(SecurityFacts s)
    {
        const string id = "security.uac";
        var settings = Settings("UserAccountControlSettings.exe", "check.action.uac");
        return (s.AccountControlOn, s.AccountControlSilent) switch
        {
            (null, _) => Unknown(id),
            (false, _) => new CheckResult(id, CheckStatus.Problem, "off", [], settings),
            (true, true) => new CheckResult(id, CheckStatus.Problem, "silent", [], settings),
            _ => new CheckResult(id, CheckStatus.Good, "on", []),
        };
    }

    private static CheckResult Tpm(int? version)
    {
        const string id = "security.tpm";
        return version switch
        {
            null => Unknown(id),
            >= 2 => new CheckResult(id, CheckStatus.Good, "on", []),
            1 => new CheckResult(id, CheckStatus.Consider, "old", []),
            _ => new CheckResult(id, CheckStatus.Consider, "off", []),
        };
    }
}
