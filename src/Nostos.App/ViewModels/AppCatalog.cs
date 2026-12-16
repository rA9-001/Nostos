using Nostos.Core.Localization;

namespace Nostos.App.ViewModels;

/// <summary>A program the Install view suggests, by its winget id.</summary>
public sealed record CatalogApp(string Id, string Name, string Category, string English, string German)
{
    public string Description => Strings.Language == Language.German ? German : English;
}

/// <summary>
/// The programs the Install view offers without a search: common ones people set a PC up with.
///
/// Every id is checked against winget by a test, so a program renamed or withdrawn there fails the
/// build rather than a click. Search finds everything else winget has.
/// </summary>
public static class AppCatalog
{
    public static readonly string[] Categories = ["browsers", "chat", "gaming", "media", "tools", "office", "security", "hardware", "developer"];

    public static readonly IReadOnlyList<CatalogApp> All =
    [
        new("Mozilla.Firefox", "Firefox", "browsers", "Mozilla's browser, independent of Google.", "Der Browser von Mozilla, unabhängig von Google."),
        new("Google.Chrome", "Google Chrome", "browsers", "Google's browser.", "Der Browser von Google."),
        new("Brave.Brave", "Brave", "browsers", "A Chrome-based browser that blocks ads and trackers.", "Ein Browser auf Chrome-Basis, der Werbung und Tracker blockiert."),
        new("LibreWolf.LibreWolf", "LibreWolf", "browsers", "Firefox with privacy settings switched on.", "Firefox mit eingeschalteten Datenschutz-Einstellungen."),
        new("Vivaldi.Vivaldi", "Vivaldi", "browsers", "A browser with many settings and built-in tools.", "Ein Browser mit vielen Einstellungen und eingebauten Werkzeugen."),

        new("Discord.Discord", "Discord", "chat", "Voice and text chat, mostly for gaming.", "Sprach- und Textchat, vor allem zum Spielen."),
        new("Telegram.TelegramDesktop", "Telegram", "chat", "Messenger, on the desktop.", "Messenger für den Desktop."),
        new("OpenWhisperSystems.Signal", "Signal", "chat", "Encrypted messenger, linked to your phone.", "Verschlüsselter Messenger, mit dem Handy verbunden."),
        new("Zoom.Zoom", "Zoom", "chat", "Video calls and meetings.", "Videoanrufe und Besprechungen."),
        new("Microsoft.Teams", "Microsoft Teams", "chat", "Microsoft's chat and meetings.", "Chat und Besprechungen von Microsoft."),
        new("SlackTechnologies.Slack", "Slack", "chat", "Team chat.", "Team-Chat."),
        new("Mozilla.Thunderbird", "Thunderbird", "chat", "E-mail and calendar.", "E-Mail und Kalender."),

        new("Valve.Steam", "Steam", "gaming", "The biggest PC game store and launcher.", "Der größte Spiele-Shop und Launcher für PC."),
        new("EpicGames.EpicGamesLauncher", "Epic Games Launcher", "gaming", "Epic's store, with free games every week.", "Der Shop von Epic, mit Gratisspielen jede Woche."),
        new("GOG.Galaxy", "GOG Galaxy", "gaming", "GOG's launcher, for games without copy protection.", "Der Launcher von GOG, für Spiele ohne Kopierschutz."),
        new("Ubisoft.Connect", "Ubisoft Connect", "gaming", "Ubisoft's launcher.", "Der Launcher von Ubisoft."),
        new("ElectronicArts.EADesktop", "EA app", "gaming", "EA's launcher.", "Der Launcher von EA."),
        new("Blizzard.BattleNet", "Battle.net", "gaming", "Blizzard's and Activision's launcher.", "Der Launcher von Blizzard und Activision."),
        new("Guru3D.Afterburner", "MSI Afterburner", "gaming", "Shows FPS and temperatures in games, and tunes the graphics card.", "Zeigt FPS und Temperaturen im Spiel und stellt die Grafikkarte ein."),

        new("VideoLAN.VLC", "VLC", "media", "Plays any video or audio file.", "Spielt jede Video- und Audiodatei ab."),
        new("Spotify.Spotify", "Spotify", "media", "Music streaming.", "Musik-Streaming."),
        new("OBSProject.OBSStudio", "OBS Studio", "media", "Records and streams the screen.", "Nimmt den Bildschirm auf und streamt ihn."),
        new("HandBrake.HandBrake", "HandBrake", "media", "Converts and shrinks videos.", "Wandelt Videos um und macht sie kleiner."),
        new("Audacity.Audacity", "Audacity", "media", "Records and edits audio.", "Nimmt Audio auf und schneidet es."),
        new("DuongDieuPhap.ImageGlass", "ImageGlass", "media", "A fast image viewer.", "Ein schneller Bildbetrachter."),
        new("ShareX.ShareX", "ShareX", "media", "Screenshots and screen recordings, with editing.", "Screenshots und Bildschirmaufnahmen, mit Bearbeitung."),

        new("7zip.7zip", "7-Zip", "tools", "Opens and makes zip, rar and 7z archives.", "Öffnet und erstellt Zip-, Rar- und 7z-Archive."),
        new("voidtools.Everything", "Everything", "tools", "Finds any file on the PC instantly.", "Findet jede Datei auf dem PC sofort."),
        new("Microsoft.PowerToys", "PowerToys", "tools", "Microsoft's extra tools for Windows.", "Zusätzliche Werkzeuge von Microsoft für Windows."),
        new("Notepad++.Notepad++", "Notepad++", "tools", "A text editor that does much more than Notepad.", "Ein Texteditor, der viel mehr kann als der Editor."),
        new("AntibodySoftware.WizTree", "WizTree", "tools", "Shows what fills a drive, in seconds.", "Zeigt in Sekunden, was ein Laufwerk füllt."),
        new("qBittorrent.qBittorrent", "qBittorrent", "tools", "A torrent client without ads.", "Ein Torrent-Programm ohne Werbung."),
        new("Microsoft.WindowsTerminal", "Windows Terminal", "tools", "Microsoft's modern command line.", "Die moderne Befehlszeile von Microsoft."),

        new("TheDocumentFoundation.LibreOffice", "LibreOffice", "office", "A free office suite: documents, spreadsheets, presentations.", "Ein kostenloses Office-Paket: Texte, Tabellen, Präsentationen."),
        new("SumatraPDF.SumatraPDF", "SumatraPDF", "office", "A small, fast PDF reader.", "Ein kleiner, schneller PDF-Leser."),
        new("Obsidian.Obsidian", "Obsidian", "office", "Notes, kept as files on your PC.", "Notizen, als Dateien auf Ihrem PC."),

        new("KeePassXCTeam.KeePassXC", "KeePassXC", "security", "A password manager that keeps everything on your PC.", "Ein Passwort-Manager, der alles auf Ihrem PC behält."),
        new("Bitwarden.Bitwarden", "Bitwarden", "security", "A password manager, synced across devices.", "Ein Passwort-Manager, über Geräte hinweg abgeglichen."),
        new("Malwarebytes.Malwarebytes", "Malwarebytes", "security", "A second opinion beside Windows Security.", "Eine zweite Meinung neben der Windows-Sicherheit."),

        new("CPUID.CPU-Z", "CPU-Z", "hardware", "Shows the processor, memory and mainboard in detail.", "Zeigt Prozessor, Arbeitsspeicher und Mainboard im Detail."),
        new("TechPowerUp.GPU-Z", "GPU-Z", "hardware", "Shows the graphics card in detail.", "Zeigt die Grafikkarte im Detail."),
        new("CrystalDewWorld.CrystalDiskInfo", "CrystalDiskInfo", "hardware", "Shows how healthy your drives are.", "Zeigt, wie gesund Ihre Laufwerke sind."),

        new("Microsoft.VisualStudioCode", "Visual Studio Code", "developer", "Microsoft's code editor.", "Der Code-Editor von Microsoft."),
        new("Git.Git", "Git", "developer", "Version control for code.", "Versionsverwaltung für Code."),
        new("OpenJS.NodeJS.LTS", "Node.js (LTS)", "developer", "JavaScript outside the browser.", "JavaScript außerhalb des Browsers."),
        new("Python.Python.3.13", "Python 3.13", "developer", "The Python programming language.", "Die Programmiersprache Python."),
        new("WinSCP.WinSCP", "WinSCP", "developer", "Copies files to and from servers.", "Kopiert Dateien von und zu Servern."),
        new("PuTTY.PuTTY", "PuTTY", "developer", "SSH and terminal connections to servers.", "SSH- und Terminal-Verbindungen zu Servern."),
    ];
    /// <summary>Where the logo for a program on the list is kept, built into the app.</summary>
    public static Uri IconUri(string id) => new($"avares://Nostos/Assets/AppIcons/{id}.png");

    /// <summary>The logo for a program on the list, or null for one that is not on it.</summary>
    public static Avalonia.Media.Imaging.Bitmap? Icon(string id)
    {
        try
        {
            var uri = IconUri(id);
            if (!Avalonia.Platform.AssetLoader.Exists(uri))
                return null;
            using var stream = Avalonia.Platform.AssetLoader.Open(uri);
            return new Avalonia.Media.Imaging.Bitmap(stream);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            // Without a renderer (tests) or a broken file: the initial is drawn instead.
            return null;
        }
    }
}
