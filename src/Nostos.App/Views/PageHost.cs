using Avalonia;
using Avalonia.Controls;

namespace Nostos.App.Views;

/// <summary>
/// Shows one page of the window and keeps the ones already visited.
///
/// The stock tab control holds a single page: leaving one takes it out of the window, and coming
/// back builds every row, style and binding on it again. On the pages with long lists that was 30
/// to 100 ms with the window unable to answer, on every visit. Here a page is built the first time
/// it is opened, and after that only shown and hidden.
///
/// A hidden page is not measured, not drawn and not animated, so keeping it costs memory only.
/// </summary>
public sealed class PageHost : Control
{
    public static readonly StyledProperty<object?> PageProperty =
        AvaloniaProperty.Register<PageHost, object?>(nameof(Page));

    /// <summary>The page on screen. Bound to the tab control's selected content.</summary>
    public object? Page
    {
        get => GetValue(PageProperty);
        set => SetValue(PageProperty, value);
    }

    protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
    {
        base.OnPropertyChanged(change);

        if (change.Property == PageProperty)
            Show(change.NewValue as Control);
    }

    private void Show(Control? page)
    {
        // Visual children only. A page already belongs to its tab, which is where it gets its
        // data context from; adding it as a logical child as well would be refused.
        if (page is not null && !VisualChildren.Contains(page))
            VisualChildren.Add(page);

        foreach (var child in VisualChildren)
            child.IsVisible = ReferenceEquals(child, page);

        InvalidateMeasure();
    }
}
