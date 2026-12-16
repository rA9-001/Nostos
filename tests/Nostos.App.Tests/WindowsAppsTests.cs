using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;

namespace Nostos.App.Tests;

/// <summary>The Windows apps view, over packages that exist only in memory.</summary>
public sealed class WindowsAppsTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private sealed class FakeApps : IWindowsAppsSource
    {
        public HashSet<string> Here { get; } = new(StringComparer.OrdinalIgnoreCase)
        {
            "Clipchamp.Clipchamp", "Microsoft.BingNews", "Microsoft.Copilot", "Microsoft.GamingApp",
        };

        public List<string> Done { get; } = [];
        public string? Refuse { get; init; }

        public IReadOnlySet<string> Installed() => new HashSet<string>(Here, StringComparer.OrdinalIgnoreCase);

        public Task<string?> RemoveAsync(string package)
        {
            Done.Add("remove " + package);
            if (package == Refuse)
                return Task.FromResult<string?>("in use");
            Here.Remove(package);
            return Task.FromResult<string?>(null);
        }

        public List<string> AskedForLogos { get; } = [];

        public List<string> AskedForLocal { get; } = [];

        public string? LocalLogo(string package)
        {
            AskedForLocal.Add(package);
            return package == "Microsoft.Copilot" ? "no-such-logo.png" : null;
        }

        public Task<IReadOnlyDictionary<string, string>> StoreLogosAsync(IReadOnlyCollection<string> ids)
        {
            AskedForLogos.AddRange(ids);
            return Task.FromResult<IReadOnlyDictionary<string, string>>(new Dictionary<string, string>());
        }

        public Task<AppUpdateResult> RestoreAsync(string storeId)
        {
            Done.Add("store " + storeId);
            var info = WindowsAppsViewModel.Known.Single(k => k.StoreId == storeId);
            Here.Add(info.Package);
            return Task.FromResult(new AppUpdateResult(storeId, AppUpdateOutcome.Updated));
        }
    }

    private static (WindowsAppsViewModel Page, FakeApps Apps, List<string> Recorded) Loaded(FakeApps? apps = null)
    {
        apps ??= new FakeApps();
        var recorded = new List<string>();
        var page = new WindowsAppsViewModel(apps, (row, removed, ok) =>
        {
            recorded.Add($"{(removed ? "removed" : "restored")} {row.Info.Package} {ok}");
            return Task.CompletedTask;
        });
        page.Load();
        return (page, apps, recorded);
    }

    private static WindowsAppGroup Group(WindowsAppsViewModel page, WindowsAppKind kind) => page.Groups.Single(g => g.Kind == kind);

    [Fact]
    public void Each_group_offers_what_suits_it()
    {
        var (page, _, _) = Loaded();

        Assert.Equal("Remove all (2)", Group(page, WindowsAppKind.Safe).RemoveAllText);
        Assert.Equal("Get all back (11)", Group(page, WindowsAppKind.Useful).RestoreAllText);
        Assert.Equal($"4 of the {WindowsAppsViewModel.Known.Count} apps below are installed, {WindowsAppsViewModel.Known.Count - 4} are not.", page.Summary);
        Assert.Equal(11, Group(page, WindowsAppKind.Useful).RestoreCount);
        Assert.All(WindowsAppsViewModel.Known, k => Assert.NotNull(k.CatalogueId));
        // Copilot is installed, so Your choice can remove it with the rest; the Xbox app is
        // installed too, but Xbox has no remove-all, nor do the useful tools.
        Assert.Equal(1, Group(page, WindowsAppKind.Choice).RemoveCount);
        Assert.False(Group(page, WindowsAppKind.Xbox).HasRemoveAll);
        Assert.False(Group(page, WindowsAppKind.Useful).HasRemoveAll);
        Assert.Equal(2, Group(page, WindowsAppKind.Xbox).RestoreCount);

        // Everything restorable, across every group: all but the four installed and those the
        // Store can no longer install (none of which the fake has installed).
        Assert.Equal(WindowsAppsViewModel.Known.Count - 4 - WindowsAppsViewModel.Known.Count(k => k.StoreId is null), page.RestorableCount);
        Assert.Equal($"Get everything back ({page.RestorableCount})", page.RestoreEverythingText);

        var tips = Group(page, WindowsAppKind.Safe).Rows.Single(r => r.Name == "Tips");
        Assert.True(tips.CannotRestore);
    }

    [Fact]
    public async Task Remove_all_takes_the_safe_ones_only_and_records_each()
    {
        var (page, apps, recorded) = Loaded();

        await page.RemoveAllCommand.ExecuteAsync(Group(page, WindowsAppKind.Safe));

        Assert.Equal(["remove Clipchamp.Clipchamp", "remove Microsoft.BingNews"], apps.Done);
        Assert.Contains("Microsoft.Copilot", apps.Here);
        Assert.Equal(["removed Clipchamp.Clipchamp True", "removed Microsoft.BingNews True"], recorded);
        Assert.False(Group(page, WindowsAppKind.Safe).HasRemoveAll);
        Assert.True(Group(page, WindowsAppKind.Safe).Rows.Single(r => r.Name == "Clipchamp").CanRestore);
    }

    [Fact]
    public async Task Get_it_back_installs_from_the_store_and_a_refusal_says_why()
    {
        var (page, apps, _) = Loaded(new FakeApps { Refuse = "Microsoft.Copilot" });
        var calculator = Group(page, WindowsAppKind.Useful).Rows.Single(r => r.Name == "Calculator");

        await page.RestoreCommand.ExecuteAsync(calculator);
        Assert.Equal("store 9WZDNCRFHVN5", apps.Done[^1]);
        Assert.True(calculator.IsInstalled);

        var copilot = Group(page, WindowsAppKind.Choice).Rows.Single(r => r.Name == "Copilot");
        await page.RemoveCommand.ExecuteAsync(copilot);
        Assert.Equal("in use", copilot.Problem);
        Assert.True(copilot.IsInstalled);
        Assert.StartsWith("0 done, 1 did not work", page.Notice, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Logos_come_from_the_package_when_installed_and_from_the_store_otherwise()
    {
        var (page, apps, _) = Loaded();
        await page.IconsLoaded;

        // Only what is installed has a package to look in. Copilot's logo there would not open, so
        // the Store is asked for it like the rest; Solitaire cannot be installed by id any more but
        // the catalogue still has its logo, and is asked for by that.
        Assert.Equal(["Clipchamp.Clipchamp", "Microsoft.BingNews", "Microsoft.Copilot", "Microsoft.GamingApp"], apps.AskedForLocal.Order());
        Assert.Contains("9NHT9RB2F4HD", apps.AskedForLogos);
        Assert.Contains("9WZDNCRFHWD2", apps.AskedForLogos);
        Assert.Contains("9WZDNCRFHVN5", apps.AskedForLogos);
        Assert.Equal(apps.AskedForLogos.Count, apps.AskedForLogos.Distinct().Count());
    }

    [Fact]
    public void The_store_catalogue_answer_gives_one_logo_per_product()
    {
        const string json = """
            {"Products":[
              {"ProductId":"9WZDNCRFHVN5","LocalizedProperties":[{"Images":[
                {"ImagePurpose":"Screenshot","Width":3840,"Height":2160,"Uri":"//x/shot"},
                {"ImagePurpose":"Logo","Width":50,"Height":50,"Uri":"//x/50"},
                {"ImagePurpose":"Logo","Width":100,"Height":100,"Uri":"//x/100"},
                {"ImagePurpose":"Logo","Width":75,"Height":75,"Uri":"//x/75"}]}]},
              {"ProductId":"9P1J8S7CCWWT","LocalizedProperties":[{"Images":[
                {"ImagePurpose":"Tile","Width":310,"Height":150,"Uri":"//x/wide"},
                {"ImagePurpose":"Tile","Width":44,"Height":44,"Uri":"//x/44"}]}]},
              {"ProductId":"NOIMAGES","LocalizedProperties":[]}
            ]}
            """;

        Assert.Equal(
            [("9WZDNCRFHVN5", "https://x/75"), ("9P1J8S7CCWWT", "https://x/44")],
            StoreIcons.LogoUrls(json).ToList());
    }

    [Fact]
    public void A_desktop_programs_logo_is_asked_for_small()
    {
        const string json = """
            {"Payload":{"Images":[
              {"ImageType":"screenshot","Url":"https://images-eds-ssl.xboxlive.com/image?url=shot&format=source"},
              {"ImageType":"logo","Url":"https://images-eds-ssl.xboxlive.com/image?url=abc&format=source","Width":2160}]}}
            """;

        Assert.Equal("https://images-eds-ssl.xboxlive.com/image?url=abc&format=png&w=128&h=128", StoreIcons.DesktopLogoUrl(json));
        Assert.Null(StoreIcons.DesktopLogoUrl("""{"Payload":{}}"""));
    }

    [Fact]
    public async Task Get_everything_back_restores_every_group_and_nothing_twice()
    {
        var (page, apps, _) = Loaded();
        var expected = page.RestorableCount;

        await page.RestoreAllCommand.ExecuteAsync(null);

        Assert.Equal(expected, apps.Done.Count);
        Assert.All(apps.Done, d => Assert.StartsWith("store ", d, StringComparison.Ordinal));
        Assert.Equal(apps.Done.Count, apps.Done.Distinct().Count());
        Assert.Equal(0, page.RestorableCount);
        Assert.False(page.HasRestorable);
    }

    [Fact]
    public void Every_known_app_is_listed_once_with_both_languages_and_a_valid_store_id()
    {
        Assert.Equal(WindowsAppsViewModel.Known.Count, WindowsAppsViewModel.Known.Select(k => k.Package).Distinct().Count());
        Assert.All(WindowsAppsViewModel.Known, k =>
        {
            Assert.False(string.IsNullOrWhiteSpace(k.English) || string.IsNullOrWhiteSpace(k.German), k.Package);
            if (k.StoreId is { } id)
                Assert.Matches("^[0-9A-Z]{12,14}$", id);
        });
        Assert.All(WindowsAppsViewModel.Known.Where(k => k.Kind == WindowsAppKind.Useful), k => Assert.NotNull(k.StoreId));
    }
}
