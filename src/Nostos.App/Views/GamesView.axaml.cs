using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.Markup.Xaml;
using Avalonia.Platform.Storage;
using Nostos.App.Localization;
using Nostos.App.ViewModels;
using Nostos.Core.Localization;

namespace Nostos.App.Views;

public partial class GamesView : UserControl
{
    public GamesView() => AvaloniaXamlLoader.Load(this);

    /// <summary>
    /// Adds a game by its program, for launchers the tab cannot read. The file picker is the
    /// view's job; what happens to the path is the view model's.
    /// </summary>
    private async void OnAddClick(object? sender, RoutedEventArgs e)
    {
        if (DataContext is not GamesViewModel games || TopLevel.GetTopLevel(this)?.StorageProvider is not { } storage)
            return;

        var picked = await storage.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            Title = Strings.Get("games.add.title"),
            AllowMultiple = false,
            FileTypeFilter = [new FilePickerFileType(Strings.Get("games.add.filter")) { Patterns = ["*.exe"] }],
        });

        if (picked.FirstOrDefault()?.TryGetLocalPath() is { } path)
            await games.AddAsync(path);
    }
}
