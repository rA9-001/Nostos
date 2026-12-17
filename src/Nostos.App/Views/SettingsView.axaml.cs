using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.Markup.Xaml;
using Avalonia.Platform.Storage;
using Nostos.App.ViewModels;
using Nostos.Core.Localization;

namespace Nostos.App.Views;

public partial class SettingsView : UserControl
{
    public SettingsView() => AvaloniaXamlLoader.Load(this);

    /// <summary>Picks a settings zip; the window reads it and asks before applying anything.</summary>
    private async void OnImport(object? sender, RoutedEventArgs e)
    {
        if (TopLevel.GetTopLevel(this) is not { StorageProvider: { } storage, DataContext: MainWindowViewModel window })
            return;

        var picked = await storage.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            Title = Strings.Get("transfer.import.title"),
            AllowMultiple = false,
            FileTypeFilter = [new FilePickerFileType(Strings.Get("transfer.import.filter")) { Patterns = ["*.zip"] }],
        });

        if (picked.FirstOrDefault()?.TryGetLocalPath() is { } path)
        {
            try
            {
                window.PrepareImport(path);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidDataException)
            {
                window.PrepareImport(null);
            }
        }
    }
}
