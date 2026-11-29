using Avalonia.Controls;
using Avalonia.Markup.Xaml;

namespace Nostos.App.Views;

public partial class NvidiaView : UserControl
{
    public NvidiaView() => AvaloniaXamlLoader.Load(this);
}
