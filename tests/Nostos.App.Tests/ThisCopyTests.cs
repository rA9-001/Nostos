using Nostos.App.Startup;
using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Win32.Removal;
using Nostos.Win32.ServiceControl;
using Nostos.Win32.Updates;

namespace Nostos.App.Tests;

/// <summary>
/// "Which Nostos is this, where is it, and is it current" -- the This copy card in Settings and
/// the version chip in the header.
///
/// The case these exist for is real: a machine whose installed service was a build from months
/// earlier, with nothing on screen saying so, while the app beside it was current.
/// </summary>
public sealed class ThisCopyTests
{
    private static readonly BuildVersion App040 = new(new Version(0, 4, 0, 0), "454abef");

    private sealed class FixedInstall(InstallFacts facts) : IInstallInfo
    {
        public int Reads { get; private set; }

        public InstallFacts Facts { get; set; } = facts;

        public InstallFacts Read()
        {
            Reads++;
            return Facts;
        }
    }

    private sealed class Host : ISettingsHost
    {
        public int OutstandingCount => 0;
        public string? AvailableUpdate { get; set; }
        public int Installs { get; private set; }

        public Task<string> CheckForUpdatesAsync(CancellationToken ct = default) => Task.FromResult("");

        public Task InstallUpdateAsync()
        {
            Installs++;
            return Task.CompletedTask;
        }

        public Task<int> RevertEverythingAsync(CancellationToken ct = default) => Task.FromResult(0);

        public Task DetachAsync() => Task.CompletedTask;
    }

    private sealed class Store(AppSettings settings) : ISettingsStore
    {
        public AppSettings Load() => settings;

        public bool Save(AppSettings updated)
        {
            settings = updated;
            return true;
        }
    }

    private sealed class NoRemover : ISystemRemover
    {
        public RemovalTargets Inspect() => new(false, @"C:\ProgramData\Nostos", false, null,
            @"C:\Games\Nostos", @"C:\Games\Nostos\Nostos.exe", false, null);

        public Task<RemovalResult> RemoveAsync(CancellationToken ct = default) => throw new NotSupportedException();
    }

    private static InstallFacts Folder(ServiceFacts service, BuildVersion? version = null, bool portable = false)
        => new(version ?? App040, @"C:\Games\Nostos\Nostos.exe", InstallKind.Folder, ServiceBeside: true, portable,
            portable ? @"C:\Games\Nostos\data" : @"C:\ProgramData\Nostos", service);

    private static ServiceFacts Running(BuildVersion? version, string path = @"C:\Games\Nostos\Nostos.Service.exe")
        => new(ServiceState.Running, path, version);

    private static (SettingsViewModel Settings, Host Host, FixedInstall Install) Build(
        InstallFacts facts, DateTimeOffset? lastChecked = null)
    {
        Strings.Language = Language.English;
        var host = new Host();
        var install = new FixedInstall(facts);
        var store = new Store(new AppSettings { LastCheckedUtc = lastChecked });
        return (new SettingsViewModel(host, new NoRemover(), store, install), host, install);
    }

    // ------------------------------------------------------------- versions

    [Theory]
    [InlineData("0.4.0+454abefa7e00b301d6b4a3d45494b5c08a720d88", "0.4.0", "454abef")]
    [InlineData("0.4.0", "0.4.0", null)]
    [InlineData("0.0.0+76ac7f52eddf83fd1809355a19f19032870f6c4e", "0.0.0", "76ac7f5")]
    [InlineData("1.2.3-beta+abc", "1.2.3", "abc")]
    [InlineData("1.2", "1.2.0", null)]
    public void A_file_version_is_read_with_its_commit(string text, string number, string? commit)
    {
        var version = BuildVersion.Parse(text)!;

        Assert.Equal(number, version.NumberText);
        Assert.Equal(commit, version.Commit);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("not a version")]
    public void Something_that_is_not_a_version_is_not_read_as_one(string? text)
        => Assert.Null(BuildVersion.Parse(text));

    [Fact]
    public void A_development_build_says_so_with_its_commit()
    {
        var (settings, _, _) = Build(Folder(Running(null), BuildVersion.Parse("0.0.0+76ac7f52")));

        Assert.Equal("Development build, commit 76ac7f5", settings.CopyVersionText);
    }

    [Fact]
    public void A_release_shows_its_number_and_commit()
    {
        var (settings, _, _) = Build(Folder(Running(App040)));

        Assert.Equal("0.4.0 (454abef)", settings.CopyVersionText);
        Assert.Equal(@"C:\Games\Nostos\Nostos.exe", settings.CopyLocationText);
        Assert.Equal(@"C:\ProgramData\Nostos", settings.CopyDataText);
    }

    // ------------------------------------------------------------------ kind

    [Fact]
    public void The_kind_says_whether_it_is_one_file_or_a_folder_and_whether_it_is_portable()
    {
        var (folder, _, _) = Build(Folder(Running(App040)));
        Assert.Equal("Folder install, with the nos command and the background service beside it", folder.CopyKindText);

        // A development build's output folder has no service beside it, and must not claim one.
        var (devFolder, _, _) = Build(Folder(Running(App040)) with { ServiceBeside = false });
        Assert.Equal("Folder install, without the background service beside it", devFolder.CopyKindText);

        var single = new InstallFacts(App040, @"D:\Nostos.exe", InstallKind.SingleFile, false, true, @"D:\data",
            new ServiceFacts(ServiceState.NotInstalled, null, null));
        var (portable, _, _) = Build(single);
        Assert.Equal("Single file (Nostos.exe), portable: its settings and history are kept beside it", portable.CopyKindText);
        // A portable copy kept its record beside itself and does not use the service.
        Assert.StartsWith("Not installed. This copy changes the machine itself", portable.ServiceText, StringComparison.Ordinal);
        Assert.False(portable.HasServicePath);

        // An installed one-file copy carries the service and sets it up when it starts.
        var (installed, _, _) = Build(single with { IsPortable = false });
        Assert.StartsWith("Not installed. This file carries it", installed.ServiceText, StringComparison.Ordinal);
        Assert.False(portable.HasServiceWarning);
    }

    // --------------------------------------------------------------- service

    [Fact]
    public void A_matching_service_is_described_without_a_warning()
    {
        var (settings, _, _) = Build(Folder(Running(App040)));

        Assert.Equal("Version 0.4.0 (454abef), running.", settings.ServiceText);
        Assert.Equal(@"C:\Games\Nostos\Nostos.Service.exe", settings.ServicePathText);
        Assert.Null(settings.ServiceWarning);
    }

    [Fact]
    public void A_service_from_a_different_build_is_called_out()
    {
        var (settings, _, _) = Build(Folder(Running(new BuildVersion(new Version(0, 3, 0, 0), "df18d11"))));

        Assert.Equal(
            "The service is version 0.3.0 (df18d11) and this app is 0.4.0 (454abef). They are different builds, so the service may not know about things this app does. Updating replaces both together.",
            settings.ServiceWarning);
    }

    [Fact]
    public void Two_development_builds_from_different_commits_count_as_different()
    {
        // Every local build is 0.0.0, so the number alone would call these the same.
        var app = BuildVersion.Parse("0.0.0+aaaaaaa1")!;
        var service = BuildVersion.Parse("0.0.0+76ac7f52")!;
        var (settings, _, _) = Build(Folder(Running(service), app));

        Assert.True(settings.HasServiceWarning);
        Assert.Contains("0.0.0 (76ac7f5)", settings.ServiceWarning);

        var (same, _, _) = Build(Folder(Running(app), app));
        Assert.False(same.HasServiceWarning);
    }

    [Fact]
    public void A_service_whose_file_is_gone_is_the_warning_that_matters_most()
    {
        const string missing = @"D:\Old\Nostos\Nostos.Service.exe";
        var (settings, _, _) = Build(Folder(new ServiceFacts(ServiceState.Stopped, missing, null, FileExists: false)));

        Assert.Equal(
            $"The service is registered to start from {missing}, which no longer exists, so Windows will fail to start it after the next restart.",
            settings.ServiceWarning);
    }

    [Fact]
    public void A_service_running_from_another_copy_is_named()
    {
        var (settings, _, _) = Build(Folder(Running(App040, @"D:\Other\Nostos.Service.exe")));

        Assert.Equal(
            @"The service runs from D:\Other, a different copy from this one, so changes made through it are made by that copy's build.",
            settings.ServiceWarning);
    }

    [Fact]
    public void A_portable_copy_says_it_does_not_use_the_service_and_does_not_warn_about_its_version()
    {
        var (settings, _, _) = Build(Folder(Running(new BuildVersion(new Version(0, 3, 0, 0), null)), portable: true));

        Assert.Equal("Version 0.3.0, running. This copy is portable and does not use it.", settings.ServiceText);
        Assert.Null(settings.ServiceWarning);
    }

    [Fact]
    public void A_folder_install_without_the_service_says_what_that_means()
    {
        var (settings, _, _) = Build(Folder(new ServiceFacts(ServiceState.NotInstalled, null, null)));

        Assert.Equal(
            "Not installed. This copy changes the machine itself, so machine-wide tweaks need it started as administrator.",
            settings.ServiceText);
    }

    // --------------------------------------------------------------- updates

    [Fact]
    public void The_update_line_says_whether_this_copy_is_current()
    {
        var (unchecked_, _, _) = Build(Folder(Running(App040)));
        Assert.Equal("Not checked for a newer release yet.", unchecked_.UpdateStatusText);

        var (current, _, _) = Build(Folder(Running(App040)), lastChecked: DateTimeOffset.UtcNow);
        Assert.Equal("0.4.0 is the newest release.", current.UpdateStatusText);
        Assert.False(current.HasAvailableUpdate);
    }

    [Fact]
    public void An_available_update_is_offered_in_settings_too()
    {
        var (settings, host, _) = Build(Folder(Running(App040)), lastChecked: DateTimeOffset.UtcNow);
        host.AvailableUpdate = "0.5.0";
        settings.OnUpdateStatusChanged();

        Assert.True(settings.HasAvailableUpdate);
        Assert.Equal("Nostos 0.5.0 is available. You have 0.4.0.", settings.UpdateStatusText);
        Assert.True(settings.InstallUpdateCommand.CanExecute(null));
    }

    [Fact]
    public async Task The_update_button_in_settings_installs_through_the_window()
    {
        var (settings, host, _) = Build(Folder(Running(App040)));
        host.AvailableUpdate = "0.5.0";
        settings.OnUpdateStatusChanged();

        await settings.InstallUpdateCommand.ExecuteAsync(null);

        Assert.Equal(1, host.Installs);
    }

    [Fact]
    public void Facts_are_read_when_asked_for_and_again_each_time_the_panel_opens()
    {
        var (settings, _, install) = Build(Folder(Running(App040)));
        Assert.Equal(0, install.Reads);

        _ = settings.CopyVersionText;
        _ = settings.ServiceText;
        Assert.Equal(1, install.Reads);

        install.Facts = Folder(Running(new BuildVersion(new Version(0, 3, 0, 0), null)));
        settings.RefreshFacts();
        Assert.Equal(2, install.Reads);
        Assert.True(settings.HasServiceWarning);
    }

    // ------------------------------------------------------------------ chip

    [Fact]
    public void The_header_chip_names_the_version_and_any_newer_one()
    {
        Strings.Language = Language.English;

        Assert.Equal("v0.4.0", MainWindowViewModel.DescribeVersion(new Version(0, 4, 0, 0), null));
        Assert.Equal("v0.4.0 · 0.5.0 available", MainWindowViewModel.DescribeVersion(new Version(0, 4, 0, 0), new Version(0, 5, 0)));
        Assert.Equal("Development build", MainWindowViewModel.DescribeVersion(new Version(0, 0, 0, 0), null));
    }
}
