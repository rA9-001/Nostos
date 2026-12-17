using System.Diagnostics;
using System.Runtime.InteropServices;
using Nostos.Core.Watch;

namespace Nostos.Win32.Notifications;

/// <summary>
/// Nostos's own alert: a small card in the corner of the screen, drawn here rather than handed
/// to Windows' notifications. So it appears whether or not notifications are switched on in
/// Windows (the "Turn off notification toasts" tweak switches them off), and looks like Nostos:
/// an icon in the alert's colour, the title, what to do, and "Open the Watcher tab".
///
/// It never takes the keyboard: it is shown without activating, and a click on it does not
/// activate it either. It fades in, stays for <see cref="Shown"/> (longer while the mouse is on
/// it), and fades out; a click runs the caller's action (open Nostos), a right-click dismisses
/// it. Plain Win32 and GDI, so the watcher needs no interface library for it.
///
/// Callers decide when: during a full-screen game a popup could knock it out of full screen, so
/// the watcher waits for <see cref="NotificationState.AcceptsNow"/>.
/// </summary>
public static unsafe partial class PopupAlert
{
    public static readonly TimeSpan Shown = TimeSpan.FromSeconds(10);

    private const string ClassName = "NostosAlert";
    private const int Width = 400;
    private const int Pad = 16;
    private const int IconBox = 36;
    private const int TextLeft = Pad + IconBox + 14;

    // One popup at a time per process: the window procedure reads these.
    private static readonly Lock Gate = new();
    private static WatchAlert _alert = WatchAlerts.Example();
    private static string _caption = "", _action = "";
    private static float _scale = 1;
    private static int _textHeight;
    private static nint _captionFont, _titleFont, _textFont, _actionFont, _iconFont;
    private static bool _clicked, _closing;
    private static int _alpha, _shownMs;

    /// <summary>Shows one alert and returns when it is gone: true if it was clicked. Blocks, so callers run it on a thread of its own.</summary>
    public static bool Show(WatchAlert alert, string caption, string action)
    {
        lock (Gate)
        {
            (_alert, _caption, _action, _clicked, _closing, _alpha, _shownMs) = (alert, caption, action, false, false, 0, 0);

            // Sharp text on every monitor: sizes are in pixels at 100 % and scaled.
            SetThreadDpiAwarenessContext(-4);

            var instance = GetModuleHandleW(null);
            fixed (char* name = ClassName)
            {
                var cls = new WndClassEx
                {
                    Size = (uint)sizeof(WndClassEx),
                    Style = CsDropShadow,
                    WndProc = (nint)(delegate* unmanaged<nint, uint, nint, nint, nint>)&WndProc,
                    Instance = instance,
                    Cursor = LoadCursorW(0, IdcHand),
                    ClassName = name,
                };
                RegisterClassExW(&cls);   // fails harmlessly when already registered
            }

            var window = CreateWindowExW(WsExTopmost | WsExToolWindow | WsExNoActivate | WsExLayered, ClassName, alert.Title,
                WsPopup, 0, 0, 0, 0, 0, 0, instance, 0);
            if (window == 0)
                return false;

            try
            {
                _scale = GetDpiForWindow(window) / 96f;
                var iconFace = File.Exists(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Fonts), "SegoeIcons.ttf"))
                    ? "Segoe Fluent Icons"
                    : "Segoe MDL2 Assets";
                _captionFont = Font(11.5f, 400, "Segoe UI");
                _titleFont = Font(15, 600, "Segoe UI");
                _textFont = Font(13, 400, "Segoe UI");
                _actionFont = Font(12.5f, 600, "Segoe UI");
                _iconFont = Font(18, 400, iconFace);

                var width = Px(Width);
                _textHeight = Measure(window, _textFont, alert.Text, width - Px(TextLeft) - Px(Pad + 6));
                var height = Px(60) + _textHeight + Px(10 + 18 + 14);

                Rect area;
                SystemParametersInfoW(SpiGetWorkArea, 0, &area, 0);
                SetLayeredWindowAttributes(window, 0, 0, LwaAlpha);
                SetWindowPos(window, HwndTopmost, area.Right - width - Px(16), area.Bottom - height - Px(16), width, height,
                    SwpNoActivate | SwpShowWindow);

                // Rounded corners on Windows 11; ignored by Windows 10.
                var round = 2;
                DwmSetWindowAttribute(window, 33, &round, sizeof(int));

                SetTimer(window, FadeTimer, 15, 0);
                SetTimer(window, LifeTimer, 250, 0);

                Msg message;
                while (GetMessageW(&message, 0, 0, 0) > 0)
                {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }

                return _clicked;
            }
            finally
            {
                if (IsWindow(window))
                    DestroyWindow(window);
                foreach (var font in new[] { _captionFont, _titleFont, _textFont, _actionFont, _iconFont })
                    DeleteObject(font);
            }
        }
    }

    /// <summary>
    /// Brings the open Nostos window forward, or starts <paramref name="appPath"/> with
    /// <paramref name="argument"/> when none is open. For a click on the popup.
    /// </summary>
    public static void OpenApp(string? appPath, string argument)
    {
        foreach (var process in Process.GetProcessesByName("Nostos"))
        {
            using (process)
            {
                var window = process.MainWindowHandle;
                if (window == 0)
                    continue;
                if (IsIconic(window))
                    ShowWindow(window, 9);
                SetForegroundWindow(window);
                return;
            }
        }

        if (appPath is null || !File.Exists(appPath))
            return;
        try
        {
            var start = new ProcessStartInfo(appPath) { UseShellExecute = false };
            start.ArgumentList.Add(argument);
            Process.Start(start)?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
        }
    }

    private static int Px(float value) => (int)Math.Round(value * _scale);

    private static nint Font(float size, int weight, string face)
        => CreateFontW(-Px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face);

    private static int Measure(nint window, nint font, string text, int width)
    {
        var dc = GetDC(window);
        try
        {
            var old = SelectObject(dc, font);
            var rect = new Rect { Right = width };
            fixed (char* p = text)
                DrawTextW(dc, p, text.Length, &rect, DtWordBreak | DtCalcRect | DtNoPrefix);
            SelectObject(dc, old);
            return Math.Min(rect.Bottom, Px(92));
        }
        finally
        {
            ReleaseDC(window, dc);
        }
    }

    [UnmanagedCallersOnly]
    private static nint WndProc(nint window, uint message, nint wParam, nint lParam)
    {
        switch (message)
        {
            case WmPaint:
                Paint(window);
                return 0;

            case WmMouseActivate:
                return MaNoActivate;

            case WmLButtonUp:
                _clicked = true;
                DestroyWindow(window);
                return 0;

            case WmRButtonUp:
                _closing = true;
                return 0;

            case WmTimer when wParam == FadeTimer:
                // In to almost opaque, or out to nothing and gone.
                _alpha = _closing ? Math.Max(0, _alpha - 32) : Math.Min(250, _alpha + 32);
                SetLayeredWindowAttributes(window, 0, (byte)_alpha, LwaAlpha);
                if (_closing && _alpha == 0)
                    DestroyWindow(window);
                return 0;

            case WmTimer when wParam == LifeTimer:
                // Stays while the mouse is on it, so it can be read to the end.
                Rect bounds;
                Point cursor;
                GetWindowRect(window, &bounds);
                GetCursorPos(&cursor);
                var over = cursor.X >= bounds.Left && cursor.X < bounds.Right && cursor.Y >= bounds.Top && cursor.Y < bounds.Bottom;
                _shownMs = over ? 0 : _shownMs + 250;
                if (_shownMs >= Shown.TotalMilliseconds)
                    _closing = true;
                return 0;

            case WmDestroy:
                PostQuitMessage(0);
                return 0;
        }

        return DefWindowProcW(window, message, wParam, lParam);
    }

    // The app's palette (Styles/Palette.axaml), as COLORREF: 0x00BBGGRR.
    private const uint Background = 0x00291B16;   // SurfaceFlat #161B29
    private const uint Border = 0x00573D33;       // StrokeStrong #333D57
    private const uint Accent = 0x00FF7B8B;       // Accent #8B7BFF
    private const uint Danger = 0x00816BFF;       // Danger #FF6B81
    private const uint Warning = 0x004BC2FF;      // Warning #FFC24B
    private const uint TitleColor = 0x00F7EDE9;   // TextPrimary #E9EDF7
    private const uint TextColor = 0x00B8A093;    // Muted #93A0B8
    private const uint CaptionColor = 0x008C7366; // TextFaint #66738C

    private static uint ToneColor => _alert.Tone switch
    {
        AlertTone.Problem => Danger,
        AlertTone.Warning => Warning,
        _ => Accent,
    };

    /// <summary>The tone, a fifth of the way from the background: the icon's tile.</summary>
    private static uint Tint(uint color)
    {
        static uint Mix(uint a, uint b, int shift) => (uint)((((a >> shift) & 0xFF) * 4 + ((b >> shift) & 0xFF)) / 5) << shift;
        return Mix(Background, color, 0) | Mix(Background, color, 8) | Mix(Background, color, 16);
    }

    private static void Paint(nint window)
    {
        PaintStruct paint;
        var dc = BeginPaint(window, &paint);
        try
        {
            Rect client;
            GetClientRect(window, &client);

            Fill(dc, client, Background);
            var edge = CreateSolidBrush(Border);
            FrameRect(dc, &client, edge);
            DeleteObject(edge);
            Fill(dc, new Rect { Left = 0, Top = 0, Right = Px(3), Bottom = client.Bottom }, ToneColor);

            // The icon, on a tile of its own colour.
            var tile = new Rect { Left = Px(Pad), Top = Px(Pad), Right = Px(Pad + IconBox), Bottom = Px(Pad + IconBox) };
            var tint = CreateSolidBrush(Tint(ToneColor));
            var pen = GetStockObject(NullPen);
            var oldBrush = SelectObject(dc, tint);
            var oldPen = SelectObject(dc, pen);
            RoundRect(dc, tile.Left, tile.Top, tile.Right + 1, tile.Bottom + 1, Px(10), Px(10));
            SelectObject(dc, oldBrush);
            SelectObject(dc, oldPen);
            DeleteObject(tint);

            SetBkMode(dc, 1);
            Text(dc, _iconFont, ToneColor, _alert.Icon, tile, DtCenter | DtVCenter | DtSingleLine);

            var left = Px(TextLeft);
            var right = client.Right - Px(Pad);
            Text(dc, _captionFont, CaptionColor, _caption, new Rect { Left = left, Top = Px(13), Right = right - Px(22), Bottom = Px(30) }, DtSingleLine | DtEndEllipsis);
            Text(dc, _captionFont, CaptionColor, "✕", new Rect { Left = right - Px(14), Top = Px(13), Right = right, Bottom = Px(30) }, DtSingleLine);
            Text(dc, _titleFont, TitleColor, _alert.Title, new Rect { Left = left, Top = Px(31), Right = right, Bottom = Px(55) }, DtSingleLine | DtEndEllipsis);

            var textTop = Px(58);
            Text(dc, _textFont, TextColor, _alert.Text, new Rect { Left = left, Top = textTop, Right = right - Px(6), Bottom = textTop + _textHeight }, DtWordBreak | DtEndEllipsis);

            var actionTop = textTop + _textHeight + Px(10);
            Text(dc, _actionFont, Accent, _action, new Rect { Left = left, Top = actionTop, Right = right, Bottom = actionTop + Px(18) }, DtSingleLine | DtEndEllipsis);
        }
        finally
        {
            EndPaint(window, &paint);
        }
    }

    private static void Fill(nint dc, Rect rect, uint color)
    {
        var brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }

    private static void Text(nint dc, nint font, uint color, string text, Rect rect, uint format)
    {
        var old = SelectObject(dc, font);
        SetTextColor(dc, color);
        fixed (char* p = text)
            DrawTextW(dc, p, text.Length, &rect, format | DtNoPrefix);
        SelectObject(dc, old);
    }

    private const nint FadeTimer = 1, LifeTimer = 2;
    private const uint CsDropShadow = 0x20000;
    private const uint WsPopup = 0x80000000;
    private const uint WsExTopmost = 0x8, WsExToolWindow = 0x80, WsExLayered = 0x80000, WsExNoActivate = 0x08000000;
    private const uint WmDestroy = 0x2, WmPaint = 0xF, WmMouseActivate = 0x21, WmTimer = 0x113, WmLButtonUp = 0x202, WmRButtonUp = 0x205;
    private const nint MaNoActivate = 3;
    private const uint SwpNoActivate = 0x10, SwpShowWindow = 0x40;
    private const nint HwndTopmost = -1;
    private const uint SpiGetWorkArea = 0x30;
    private const uint LwaAlpha = 0x2;
    private const int IdcHand = 32649;
    private const int NullPen = 8;
    private const uint DtCenter = 0x1, DtVCenter = 0x4, DtWordBreak = 0x10, DtSingleLine = 0x20, DtCalcRect = 0x400, DtNoPrefix = 0x800, DtEndEllipsis = 0x8000;

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct Point { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct Msg { public nint Window; public uint Message; public nint WParam, LParam; public uint Time; public Point Pt; public uint Private; }

    [StructLayout(LayoutKind.Sequential)]
    private struct PaintStruct
    {
        public nint Dc;
        public int Erase;
        public Rect Paint;
        public int Restore, IncUpdate;
        public fixed byte Reserved[32];
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WndClassEx
    {
        public uint Size, Style;
        public nint WndProc;
        public int ClassExtra, WindowExtra;
        public nint Instance, Icon, Cursor, Background;
        public char* MenuName, ClassName;
        public nint IconSmall;
    }

    [LibraryImport("user32.dll")] private static partial ushort RegisterClassExW(WndClassEx* cls);
    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateWindowExW(uint exStyle, string className, string name, uint style, int x, int y, int w, int h, nint parent, nint menu, nint instance, nint param);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool DestroyWindow(nint window);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool IsWindow(nint window);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool IsIconic(nint window);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool ShowWindow(nint window, int command);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool SetForegroundWindow(nint window);
    [LibraryImport("user32.dll")] private static partial nint DefWindowProcW(nint window, uint message, nint wParam, nint lParam);
    [LibraryImport("user32.dll")] private static partial int GetMessageW(Msg* message, nint window, uint min, uint max);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool TranslateMessage(Msg* message);
    [LibraryImport("user32.dll")] private static partial nint DispatchMessageW(Msg* message);
    [LibraryImport("user32.dll")] private static partial void PostQuitMessage(int code);
    [LibraryImport("user32.dll")] private static partial nuint SetTimer(nint window, nint id, uint ms, nint callback);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool SetWindowPos(nint window, nint after, int x, int y, int w, int h, uint flags);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool SetLayeredWindowAttributes(nint window, uint key, byte alpha, uint flags);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool SystemParametersInfoW(uint action, uint param, void* value, uint winIni);
    [LibraryImport("user32.dll")] private static partial uint GetDpiForWindow(nint window);
    [LibraryImport("user32.dll")] private static partial nint SetThreadDpiAwarenessContext(nint context);
    [LibraryImport("user32.dll")] private static partial nint LoadCursorW(nint instance, nint name);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool GetWindowRect(nint window, Rect* rect);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool GetClientRect(nint window, Rect* rect);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool GetCursorPos(Point* point);
    [LibraryImport("user32.dll")] private static partial nint BeginPaint(nint window, PaintStruct* paint);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool EndPaint(nint window, PaintStruct* paint);
    [LibraryImport("user32.dll")] private static partial nint GetDC(nint window);
    [LibraryImport("user32.dll")] private static partial int ReleaseDC(nint window, nint dc);
    [LibraryImport("user32.dll")] private static partial int FillRect(nint dc, Rect* rect, nint brush);
    [LibraryImport("user32.dll")] private static partial int FrameRect(nint dc, Rect* rect, nint brush);
    [LibraryImport("user32.dll")] private static partial int DrawTextW(nint dc, char* text, int length, Rect* rect, uint format);
    [LibraryImport("gdi32.dll")] private static partial nint CreateSolidBrush(uint color);
    [LibraryImport("gdi32.dll")] private static partial nint GetStockObject(int index);
    [LibraryImport("gdi32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool RoundRect(nint dc, int left, int top, int right, int bottom, int width, int height);
    [LibraryImport("gdi32.dll")] private static partial nint SelectObject(nint dc, nint obj);
    [LibraryImport("gdi32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool DeleteObject(nint obj);
    [LibraryImport("gdi32.dll")] private static partial uint SetTextColor(nint dc, uint color);
    [LibraryImport("gdi32.dll")] private static partial int SetBkMode(nint dc, int mode);
    [LibraryImport("gdi32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateFontW(int height, int width, int escapement, int orientation, int weight, uint italic, uint underline,
        uint strikeOut, uint charSet, uint outPrecision, uint clipPrecision, uint quality, uint pitchAndFamily, string face);
    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial nint GetModuleHandleW(string? name);
    [LibraryImport("dwmapi.dll")] private static partial int DwmSetWindowAttribute(nint window, uint attribute, void* value, uint size);
}
