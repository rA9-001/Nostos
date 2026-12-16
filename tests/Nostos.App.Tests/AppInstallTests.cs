using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;

namespace Nostos.App.Tests;

/// <summary>The Install view of the Apps page, over a winget that exists only in memory.</summary>
public sealed class AppInstallTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private sealed class FakeCatalog : IAppInstallSource
    {
        public HashSet<string> Installed { get; } = new(StringComparer.OrdinalIgnoreCase) { "Valve.Steam" };
        public HashSet<string> Everyone { get; } = new(StringComparer.OrdinalIgnoreCase) { "Mozilla.Firefox", "7zip.7zip" };

        public Task<IReadOnlySet<string>> InstalledAsync() => Task.FromResult<IReadOnlySet<string>>(new HashSet<string>(Installed));

        public Task<IReadOnlyList<(string Name, string Id)>> SearchAsync(string query)
            => Task.FromResult<IReadOnlyList<(string, string)>>(query == "blender"
                ? [("Blender", "BlenderFoundation.Blender"), ("VLC media player", "VideoLAN.VLC")]
                : []);

        public Task<bool> ForEveryoneAsync(string id) => Task.FromResult(Everyone.Contains(id));
    }

    /// <summary>Installs by adding to the catalog's installed set, as winget would.</summary>
    private sealed class FakeWinget(FakeCatalog catalog) : IAppUpdateSource
    {
        public bool IsAvailable => true;
        public bool IsElevated { get; init; }
        public List<string> Alone { get; } = [];
        public List<string> Together { get; } = [];
        public HashSet<string> Silent { get; } = [];

        public Task<IReadOnlyList<AppUpdate>> ListAsync(CancellationToken ct) => Task.FromResult<IReadOnlyList<AppUpdate>>([]);

        public Task<AppUpdateResult> UpdateAsync(string id, CancellationToken ct)
        {
            Alone.Add(id);
            return Task.FromResult(Install(id));
        }

        public Task<bool> UpdateTogetherAsync(
            IReadOnlyList<string> ids, Action<string> started, Action<AppUpdateResult> finished, Func<bool> stop)
        {
            foreach (var id in ids)
            {
                Together.Add(id);
                started(Winget.IdOf(id));
                finished(Install(id));
            }

            return Task.FromResult(true);
        }

        private AppUpdateResult Install(string request)
        {
            var id = Winget.IdOf(request);
            if (!Silent.Contains(id))
                catalog.Installed.Add(id);
            return new AppUpdateResult(id, AppUpdateOutcome.Updated);
        }
    }

    private static async Task<(AppInstallViewModel Page, FakeCatalog Catalog, FakeWinget Winget, List<string> Recorded)> LoadedAsync(bool elevated = false)
    {
        var catalog = new FakeCatalog();
        var winget = new FakeWinget(catalog) { IsElevated = elevated };
        var recorded = new List<string>();
        var page = new AppInstallViewModel(catalog, winget, (row, ok) =>
        {
            recorded.Add($"{row.Id}:{ok}");
            return Task.CompletedTask;
        });
        await page.LoadAsync();
        return (page, catalog, winget, recorded);
    }

    private static InstallRow Row(AppInstallViewModel page, string id) => page.Rows.Single(r => r.Id == id);

    [Fact]
    public async Task What_is_already_installed_is_marked_and_cannot_be_ticked()
    {
        var (page, _, _, _) = await LoadedAsync();

        var steam = Row(page, "Valve.Steam");
        Assert.True(steam.IsInstalled);
        Assert.False(steam.CanSelect);
        Assert.Equal("✓ Installed", steam.StateText);
        Assert.False(Row(page, "Mozilla.Firefox").IsInstalled);
    }

    [Fact]
    public async Task Each_goes_the_way_winget_can_update_it_later_and_is_recorded()
    {
        var (page, _, winget, recorded) = await LoadedAsync();
        Row(page, "Mozilla.Firefox").IsSelected = true;
        Row(page, "Discord.Discord").IsSelected = true;
        Assert.Equal("Install selected (2)", page.InstallText);

        await page.InstallCommand.ExecuteAsync(null);

        // Firefox has an installer for every user, which needs the one prompt; Discord only installs
        // for this account, with ordinary rights.
        Assert.Equal(["install:Mozilla.Firefox"], winget.Together);
        Assert.Equal(["install:Discord.Discord"], winget.Alone);
        Assert.True(Row(page, "Mozilla.Firefox").IsInstalled);
        Assert.Equal(["Mozilla.Firefox:True", "Discord.Discord:True"], recorded);
        Assert.Equal("Done: 2 installed.", page.Notice);
    }

    [Fact]
    public async Task Run_as_administrator_the_for_everyone_ones_go_directly_and_the_rest_to_ordinary_rights()
    {
        var (page, _, winget, _) = await LoadedAsync(elevated: true);
        Row(page, "7zip.7zip").IsSelected = true;
        Row(page, "Discord.Discord").IsSelected = true;

        await page.InstallCommand.ExecuteAsync(null);

        Assert.Equal(["install:7zip.7zip"], winget.Alone);
        Assert.Equal(["install:Discord.Discord"], winget.Together);
    }

    [Fact]
    public async Task An_installer_that_says_done_while_winget_sees_nothing_is_a_failure()
    {
        var (page, _, winget, _) = await LoadedAsync();
        winget.Silent.Add("Discord.Discord");
        var discord = Row(page, "Discord.Discord");
        discord.IsSelected = true;

        await page.InstallCommand.ExecuteAsync(null);

        Assert.True(discord.IsFailed);
        Assert.StartsWith("The installer said it finished", discord.FailureText, StringComparison.Ordinal);
        Assert.True(discord.IsSelected);
    }

    [Fact]
    public async Task A_search_brings_winget_results_to_the_top_and_categories_filter_the_rest()
    {
        var (page, _, _, _) = await LoadedAsync();

        page.Query = "blender";
        await page.SearchCommand.ExecuteAsync(null);
        Assert.Equal(["BlenderFoundation.Blender", "VideoLAN.VLC"], page.Rows.Take(2).Select(r => r.Id));
        Assert.Equal("media", page.Rows[1].Category);

        await page.PickCategoryCommand.ExecuteAsync(page.Categories.Single(c => c.Key == "browsers"));
        Assert.All(page.Rows, r => Assert.Equal("browsers", r.Category));

        Strings.Language = Language.German;
        page.RefreshText();
        Assert.Equal("Der Browser von Mozilla, unabhängig von Google.", Row(page, "Mozilla.Firefox").Description);
    }

    [Fact]
    public void Every_suggestion_is_a_winget_id_once_in_a_category_with_a_name()
    {
        Assert.Equal(AppCatalog.All.Count, AppCatalog.All.Select(a => a.Id).Distinct(StringComparer.OrdinalIgnoreCase).Count());
        Assert.All(AppCatalog.All, app =>
        {
            Assert.True(WingetBatch.IsPackageId(app.Id), app.Id);
            Assert.Contains(app.Category, AppCatalog.Categories);
            Assert.NotEqual($"install.cat.{app.Category}", Strings.Get($"install.cat.{app.Category}"));
            Assert.False(string.IsNullOrWhiteSpace(app.English) || string.IsNullOrWhiteSpace(app.German), app.Id);
        });
    }

    [Fact]
    public void Every_program_on_the_list_has_a_logo_and_no_logo_is_left_over()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;
        var folder = Path.Combine(directory!.FullName, "src", "Nostos.App", "Assets", "AppIcons");

        var logos = Directory.EnumerateFiles(folder, "*.png").Select(Path.GetFileNameWithoutExtension).ToHashSet();
        var listed = AppCatalog.All.Select(a => a.Id).ToHashSet();

        Assert.Empty(listed.Except(logos));
        Assert.Empty(logos.Except(listed));
    }
}
