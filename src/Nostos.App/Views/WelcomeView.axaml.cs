using Avalonia.Controls;
using Avalonia.Markup.Xaml;
using Nostos.App.ViewModels;

namespace Nostos.App.Views;

/// <summary>
/// Starts the reading when the page is first on screen, rather than from the tab's IsSelected.
/// The first page is selected before any binding exists, and one bound to IsSelected wrote "not
/// selected" into it at startup: the page stayed empty and the sidebar marked nothing.
/// </summary>
public partial class WelcomeView : UserControl
{
    public WelcomeView()
    {
        AvaloniaXamlLoader.Load(this);

        // Both, because this page is in the window before the window has its view model.
        AttachedToVisualTree += (_, _) => Load();
        DataContextChanged += (_, _) => Load();
    }

    private void Load()
    {
        if (DataContext is WelcomeViewModel welcome && TopLevel.GetTopLevel(this) is not null)
            _ = welcome.LoadAsync();
    }
}
