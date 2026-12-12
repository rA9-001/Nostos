using Nostos.Core.Journal;
using Nostos.Ipc;
using Nostos.Win32.WindowsUpdate;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// How an installed Windows update lands in the journal: visible in History, and never
/// something Revert everything goes looking for, because there is no prior value to put back.
/// </summary>
public sealed class WindowsUpdateJournalTests : IDisposable
{
    private readonly string _path = Path.Combine(Path.GetTempPath(), "nostos-tests", Guid.NewGuid().ToString("n"), "journal.jsonl");

    public void Dispose()
    {
        var folder = Path.GetDirectoryName(_path)!;
        if (Directory.Exists(folder))
            Directory.Delete(folder, recursive: true);
    }

    [Fact]
    public async Task An_install_is_recorded_by_its_kb_number_and_is_not_outstanding()
    {
        var journal = new JsonlJournal(_path);
        var result = new WindowsUpdateInstallResult("11111111-1111-1111-1111-111111111111", true, false, "installed",
            Title: "2026-11 Security Update (KB5132061)", KbArticle: "KB5132061");

        await WindowsUpdateClient.RecordAsync(journal, result);

        var line = Assert.Single(await journal.ReadAllAsync());
        Assert.Equal("windows-update:KB5132061", line.TweakId);
        Assert.Equal(JournalAction.ApplyCommitted, line.Action);
        Assert.Equal("2026-11 Security Update (KB5132061)", line.Detail);
        Assert.Empty(await journal.GetOutstandingAsync());
        Assert.Equal("Windows Update: KB5132061", WindowsUpdateJournal.TitleFor(line.TweakId));
    }

    [Fact]
    public async Task A_failure_is_recorded_with_its_reason()
    {
        var journal = new JsonlJournal(_path);
        var result = new WindowsUpdateInstallResult("22222222-2222-2222-2222-222222222222", false, false,
            "the download did not complete (0x8024402C)", unchecked((int)0x8024402C), Title: "Some driver");

        await WindowsUpdateClient.RecordAsync(journal, result);

        var line = Assert.Single(await journal.ReadAllAsync());
        Assert.Equal("windows-update:22222222-2222-2222-2222-222222222222", line.TweakId);
        Assert.Equal(JournalAction.ApplyFailed, line.Action);
        Assert.Equal("the download did not complete (0x8024402C)", line.Error);
        Assert.Empty(await journal.GetOutstandingAsync());
    }

    [Theory]
    [InlineData(true, false, "found")]
    [InlineData(false, true, "found")]
    [InlineData(false, false, null)]
    public async Task An_attempt_that_never_reached_windows_update_is_not_recorded(bool needsAdmin, bool tooOld, string? title)
    {
        var journal = new JsonlJournal(_path);
        var result = new WindowsUpdateInstallResult("33333333-3333-3333-3333-333333333333", false, false, "refused",
            NeedsAdministrator: needsAdmin, Title: title, ServiceTooOld: tooOld);

        await WindowsUpdateClient.RecordAsync(journal, result);

        Assert.Empty(await journal.ReadAllAsync());
    }

    [Theory]
    [InlineData("not-a-guid")]
    [InlineData("1' or IsInstalled=1 or UpdateID='2")]
    [InlineData("")]
    public async Task Anything_but_an_update_id_is_refused_before_windows_update_is_asked(string id)
    {
        // The service takes this id from an unprivileged caller and puts it in a search. Only a
        // GUID gets that far.
        var result = await WindowsUpdateClient.InstallAsync(id);

        Assert.False(result.Succeeded);
        Assert.Equal("that is not a Windows Update id", result.Message);
    }

    [Theory]
    [InlineData(unchecked((int)0x80240044), "installing updates needs administrator rights")]
    [InlineData(unchecked((int)0x80070005), "installing updates needs administrator rights")]
    [InlineData(unchecked((int)0x8024402C), "Windows Update could not be reached")]
    [InlineData(unchecked((int)0x8024A007), "Windows is waiting for a restart before it installs anything else")]
    [InlineData(unchecked((int)0x80240FFF), null)]
    public void The_codes_worth_a_sentence_get_one(int hresult, string? reason)
        => Assert.Equal(reason, WindowsUpdateClient.Explain(hresult));
}
