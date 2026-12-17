using System.Runtime.InteropServices;

namespace Nostos.Win32.Notifications;

/// <summary>Whether this is a moment to put something on the screen.</summary>
public static partial class NotificationState
{
    /// <summary>
    /// False during a full-screen game or video, a presentation, or while the PC is locked or the
    /// screen saver runs: Windows' own judgement of when not to interrupt. A popup over an
    /// exclusive full-screen game could knock it out of full screen, so alerts wait.
    /// </summary>
    public static bool AcceptsNow()
        => SHQueryUserNotificationState(out var state) != 0 || state == AcceptsNotifications;

    private const int AcceptsNotifications = 5;

    [LibraryImport("shell32.dll")]
    private static partial int SHQueryUserNotificationState(out int state);
}
