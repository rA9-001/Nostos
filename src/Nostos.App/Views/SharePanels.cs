using Avalonia;
using Avalonia.Controls;
using Nostos.App.ViewModels;

namespace Nostos.App.Views;

/// <summary>One row of blocks, each as wide as its share of the whole.</summary>
public sealed class SharePanel : Panel
{
    private const double Gap = 2;

    protected override Size MeasureOverride(Size availableSize)
    {
        foreach (var child in Children)
            child.Measure(availableSize);

        return new Size(double.IsInfinity(availableSize.Width) ? 0 : availableSize.Width,
            Children.Count == 0 ? 0 : Children.Max(c => c.DesiredSize.Height));
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        var weights = Children.Select(c => c.DataContext is IWeighted item ? Math.Max(0, item.Weight) : 0).ToList();
        var total = weights.Sum();
        var room = Math.Max(0, finalSize.Width - Gap * Math.Max(0, Children.Count - 1));
        var x = 0.0;

        for (var i = 0; i < Children.Count; i++)
        {
            var width = total > 0 ? room * weights[i] / total : 0;
            Children[i].Arrange(new Rect(x, 0, width, finalSize.Height));
            x += width + Gap;
        }

        return finalSize;
    }
}
