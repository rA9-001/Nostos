using System.Text.RegularExpressions;
using Nostos.App.ViewModels;

namespace Nostos.App.Tests;

/// <summary>Nine entries in the sidebar; the other pages are reached from their group's switches.</summary>
public sealed class NavigationTests
{
    [Fact]
    public void The_sidebar_shows_nine_entries()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;
        var markup = File.ReadAllText(Path.Combine(directory!.FullName, "src", "Nostos.App", "Views", "MainWindow.axaml"));

        var shown = Regex.Matches(markup, @"<TabItem Header=""\{loc:Tr tab\.(\w+)\}""([^>]*)>")
            .Where(m => !m.Groups[2].Value.Contains("IsVisible=\"False\"", StringComparison.Ordinal))
            .Select(m => m.Groups[1].Value);

        Assert.Equal(
            ["home", "problems", "tweaks", "startup", "network", "securityprivacy", "games", "updates", "appsstorage"],
            shown);
    }

    [Fact]
    public async Task Opening_a_page_of_a_group_lights_the_group_and_its_switch()
    {
        var window = new MainWindowViewModel(new FakeBackend());
        await window.InitialiseAsync();

        await window.OpenPageCommand.ExecuteAsync(window.TweakPages[1]);

        Assert.Equal(MainWindowViewModel.ProfilesTab, window.SelectedTab);
        Assert.True(window.TweaksGroupSelected);
        Assert.False(window.HomeGroupSelected);
        Assert.Equal([false, true], window.TweakPages.Select(p => p.IsSelected));

        await window.OpenHistoryCommand.ExecuteAsync(null);
        Assert.True(window.HistorySelected);
        Assert.False(window.TweaksGroupSelected);
    }
}
