using Nostos.Tweaks.Native;
using Nostos.Win32.Games;

namespace Nostos.Cli.Commands;

/// <summary>
/// <c>nos games</c>: the Games tab in a terminal. Lists the games, the program each one's
/// settings apply to, and what is set. Changing one is an ordinary <c>nos apply</c> with the
/// id it prints, so it is journalled and <c>nos revert</c> undoes it.
/// </summary>
public static class GameCommands
{
    public static int Run(CommandLine commandLine)
    {
        Console.OutputEncoding = System.Text.Encoding.UTF8;

        var games = InstalledGames.List();
        if (games.Count == 0)
        {
            Console.WriteLine("No games found in Steam, Epic, GOG, Ubisoft Connect, Battle.net, Riot, Rockstar or the EA app.");
            return 0;
        }

        Console.WriteLine();
        foreach (var game in games)
        {
            var candidates = InstalledGames.Candidates(game.Folder, game.Name);
            var exe = InstalledGames.BestExecutable(game, candidates);

            Console.WriteLine($"{Ansi.Bold}{game.Name}{Ansi.Reset}  {Ansi.Dim}{game.Launcher}{Ansi.Reset}");
            if (exe is null)
            {
                Console.WriteLine($"  {Ansi.Dim}no program found in {game.Folder}{Ansi.Reset}");
                Console.WriteLine();
                continue;
            }

            Console.WriteLine($"  {exe}");
            foreach (var setting in Enum.GetValues<GameSetting>())
            {
                var value = GameGraphicsStore.Current.Read(setting, exe);
                Console.WriteLine($"  {Describe(setting),-34} {value ?? "Windows default",-16} {Ansi.Dim}{GameSettingTweak.IdFor(setting, exe)}{Ansi.Reset}");
            }

            Console.WriteLine();
        }

        Console.WriteLine($"{Ansi.Dim}Change one with:  nos apply \"<id>\" --set value=<value>{Ansi.Reset}");
        Console.WriteLine($"{Ansi.Dim}  graphics processor: 1 power saving, 2 high performance;  windowed: 1 on, 0 off;{Ansi.Reset}");
        Console.WriteLine($"{Ansi.Dim}  fullscreen: 1 turns fullscreen optimizations off;  any: default lets Windows decide.{Ansi.Reset}");
        return 0;
    }

    private static string Describe(GameSetting setting) => setting switch
    {
        GameSetting.GpuPreference => "graphics processor",
        GameSetting.WindowedOptimizations => "windowed optimizations",
        _ => "fullscreen optimizations off",
    };
}
