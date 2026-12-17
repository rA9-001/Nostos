using System.Collections;
using Avalonia;
using Avalonia.Controls;

namespace Nostos.App.Views;

public partial class SubNav : UserControl
{
    public static readonly StyledProperty<IEnumerable?> PagesProperty =
        AvaloniaProperty.Register<SubNav, IEnumerable?>(nameof(Pages));

    public IEnumerable? Pages
    {
        get => GetValue(PagesProperty);
        set => SetValue(PagesProperty, value);
    }

    public SubNav() => Avalonia.Markup.Xaml.AvaloniaXamlLoader.Load(this);
}
