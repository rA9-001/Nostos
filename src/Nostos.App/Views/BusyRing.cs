using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Metadata;
using Avalonia.Controls.Shapes;
using Avalonia.VisualTree;

namespace Nostos.App.Views;

/// <summary>
/// The turning ring that says one thing is being worked on. It turns only while it can be seen.
///
/// Its own control because hiding an animated shape does not stop it: a ring that had been shown
/// once went on turning after it was hidden, and every turn redraws the window at the full refresh
/// rate of the screen. Each page has one for its loading state, so a window somebody had clicked
/// through kept a good part of a processor core busy with nothing on screen moving.
///
/// The animation hangs on <c>:spinning</c> in Shared.axaml, and this sets that and clears it.
/// </summary>
[PseudoClasses(":spinning")]
public sealed class BusyRing : Ellipse
{
    /// <summary>This ring and everything it sits in: any of them can be what hides it.</summary>
    private Visual[] _watched = [];

    protected override void OnAttachedToVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnAttachedToVisualTree(e);

        _watched = [.. this.GetSelfAndVisualAncestors()];
        foreach (var visual in _watched)
            visual.PropertyChanged += OnWatchedChanged;

        Update();
    }

    protected override void OnDetachedFromVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnDetachedFromVisualTree(e);

        foreach (var visual in _watched)
            visual.PropertyChanged -= OnWatchedChanged;

        _watched = [];
        Update();
    }

    private void OnWatchedChanged(object? sender, AvaloniaPropertyChangedEventArgs e)
    {
        if (e.Property == IsVisibleProperty)
            Update();
    }

    /// <summary>
    /// Asked of each in turn rather than of <see cref="Visual.IsEffectivelyVisible"/>, which is
    /// brought up to date after this notification and would still give the old answer.
    /// </summary>
    private void Update()
        => PseudoClasses.Set(":spinning", _watched.Length > 0 && _watched.All(visual => visual.IsVisible));
}
