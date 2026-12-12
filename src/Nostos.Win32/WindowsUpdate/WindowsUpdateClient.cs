using System.Runtime.InteropServices;
using Nostos.Core.Journal;
using Nostos.Ipc;

namespace Nostos.Win32.WindowsUpdate;

/// <summary>One update Windows Update is offering this PC.</summary>
/// <param name="UpdateId">Windows Update's id for it, a GUID. What an install names.</param>
/// <param name="KbArticle">"KB5048685", when it has one. Drivers and definition updates often do not.</param>
/// <param name="Classification">Windows Update's own classification: "Security Updates", "Drivers", "Feature Packs" and so on.</param>
/// <param name="Severity">The MSRC severity for a security update -- "Critical", "Important" -- or null.</param>
/// <param name="MaxDownloadBytes">The most it can download, which is what Windows Update reports as its size.</param>
public sealed record WindowsUpdateInfo(
    string UpdateId,
    string Title,
    string? KbArticle,
    string? Classification,
    string? Severity,
    long MaxDownloadBytes,
    bool IsDownloaded,
    bool IsMandatory,
    bool IsDriver,
    string Description);

/// <summary>What a search found.</summary>
/// <param name="RebootPending">True when Windows is waiting for a restart to finish something already installed.</param>
public sealed record WindowsUpdateSearch(IReadOnlyList<WindowsUpdateInfo> Updates, bool RebootPending);

/// <summary>A search that did not complete, with Windows Update's result code.</summary>
public sealed class WindowsUpdateException(int hresult, string message) : Exception(message)
{
    public int Code { get; } = hresult;
}

/// <summary>
/// Searches for, downloads and installs Windows updates through the Windows Update Agent API --
/// the same COM interface Windows' own Settings page and every management tool use.
///
/// The interfaces are called through their vtables directly, slot by slot, rather than through
/// COM interop the ahead-of-time compiler cannot generate. Every slot number below was taken from
/// wuapi.h in the Windows SDK, where the C declarations list each interface's methods in vtable
/// order; the first seven are IUnknown and IDispatch.
///
/// Searching needs no privilege. Downloading and installing do: Windows Update refuses an
/// unelevated caller with WU_E_PER_MACHINE_UPDATE_ACCESS_DENIED, which is reported as such
/// rather than as a failure of the update.
///
/// Every call runs on a thread of its own in the multithreaded apartment. The agent's objects
/// are free-threaded, but the app's UI thread is single-threaded, and a search can take a minute.
/// </summary>
public static unsafe partial class WindowsUpdateClient
{
    // ------------------------------------------------------------------- ids

    private static readonly Guid ClsidUpdateSession = new("4CB43D7F-7EEE-4906-8698-60DA1C38F2FE");
    private static readonly Guid ClsidUpdateCollection = new("13639463-00DB-4646-803D-528026140D88");
    private static readonly Guid ClsidSystemInformation = new("C01B9BA0-BEA7-41BA-B604-D0A36F469133");
    private static readonly Guid IidUpdateSession = new("816858a4-260d-4260-933a-2585f1abc76b");
    private static readonly Guid IidUpdateCollection = new("07f7438c-7709-4ca5-b518-91279288134e");
    private static readonly Guid IidSystemInformation = new("ade87bf7-7b56-4275-8fab-b9b0e591844b");

    // ----------------------------------------------------------------- slots

    // IUnknown
    private const int Release = 2;

    // IUpdateSession
    private const int SessionPutClientApplicationId = 8;
    private const int SessionCreateUpdateSearcher = 12;
    private const int SessionCreateUpdateDownloader = 13;
    private const int SessionCreateUpdateInstaller = 14;

    // IUpdateSearcher
    private const int SearcherSearch = 19;

    // ISearchResult
    private const int SearchResultResultCode = 7;
    private const int SearchResultUpdates = 9;

    // IUpdateCollection
    private const int CollectionItem = 7;
    private const int CollectionCount = 10;
    private const int CollectionAdd = 12;

    // IUpdate
    private const int UpdateTitle = 7;
    private const int UpdateCategories = 11;
    private const int UpdateDescription = 15;
    private const int UpdateEulaAccepted = 16;
    private const int UpdateIdentity = 19;
    private const int UpdateIsDownloaded = 23;
    private const int UpdateIsMandatory = 27;
    private const int UpdateMaxDownloadSize = 31;
    private const int UpdateMsrcSeverity = 34;
    private const int UpdateType = 42;
    private const int UpdateKbArticleIds = 46;
    private const int UpdateAcceptEula = 47;

    // IUpdateIdentity
    private const int IdentityUpdateId = 8;

    // IStringCollection
    private const int StringsItem = 7;
    private const int StringsCount = 10;

    // ICategoryCollection / ICategory
    private const int CategoriesItem = 7;
    private const int CategoriesCount = 9;
    private const int CategoryName = 7;
    private const int CategoryType = 14;

    // IUpdateDownloader
    private const int DownloaderPutUpdates = 14;
    private const int DownloaderDownload = 16;

    // IDownloadResult
    private const int DownloadResultHResult = 7;
    private const int DownloadResultResultCode = 8;

    // IUpdateInstaller
    private const int InstallerPutUpdates = 16;
    private const int InstallerInstall = 21;

    // IInstallationResult
    private const int InstallResultHResult = 7;
    private const int InstallResultRebootRequired = 8;
    private const int InstallResultResultCode = 9;

    // ISystemInformation
    private const int SystemInfoRebootRequired = 8;

    // ----------------------------------------------------------------- codes

    private const int OrcSucceeded = 2;
    private const int OrcSucceededWithErrors = 3;
    private const int UtDriver = 2;

    public const int AccessDenied = unchecked((int)0x80070005);
    public const int PerMachineAccessDenied = unchecked((int)0x80240044);
    private const int NoUpdate = unchecked((int)0x80240024);
    private const int NameNotResolved = unchecked((int)0x8024402C);
    private const int OperationInProgress = unchecked((int)0x80240009);
    private const int RebootInProgress = unchecked((int)0x8024A007);

    /// <summary>What the agent is told the calls come from. Shows up in Windows Update's own logs.</summary>
    public const string ClientApplicationId = "Nostos";

    /// <summary>Software and drivers Windows Update offers and that are not installed or hidden.</summary>
    public const string AvailableCriteria = "IsInstalled=0 and IsHidden=0";

    // ------------------------------------------------------------------- API

    /// <summary>Asks Windows Update what is available. Contacts Microsoft; takes seconds to a minute.</summary>
    public static Task<WindowsUpdateSearch> SearchAsync()
        => OnMtaThread(() =>
        {
            using var session = CreateSession();
            using var result = Search(session, AvailableCriteria);
            var updates = new List<WindowsUpdateInfo>();
            using var collection = Get(result, SearchResultUpdates);
            var count = GetInt(collection, CollectionCount);
            for (var i = 0; i < count; i++)
            {
                using var update = Item(collection, i);
                updates.Add(Describe(update));
            }

            return new WindowsUpdateSearch(updates, RebootPendingNow());
        });

    /// <summary>True when Windows is waiting for a restart to finish installing something.</summary>
    public static Task<bool> RebootPendingAsync() => OnMtaThread(RebootPendingNow);

    /// <summary>
    /// Downloads and installs one update, found by its id. Needs administrator rights.
    ///
    /// The update is found again by a search rather than taken from anything the caller sent:
    /// in the service, the caller is an unprivileged process, and the only thing it gets to
    /// choose is which of the updates Windows Update itself is offering.
    /// </summary>
    public static Task<WindowsUpdateInstallResult> InstallAsync(string updateId)
    {
        if (!Guid.TryParse(updateId, out var id))
        {
            return Task.FromResult(new WindowsUpdateInstallResult(
                updateId, false, false, "that is not a Windows Update id"));
        }

        var canonical = id.ToString("D");
        return OnMtaThread(() =>
        {
            try
            {
                return Install(canonical);
            }
            catch (WindowsUpdateException e)
            {
                return Failure(canonical, e.Code, e.Message);
            }
        });
    }

    /// <summary>
    /// Writes an install attempt to the journal, so History shows it. An attempt that never
    /// reached Windows Update -- refused for want of elevation, or not a real id -- changed
    /// nothing, and is not recorded.
    /// </summary>
    public static Task RecordAsync(IJournal journal, WindowsUpdateInstallResult result, CancellationToken ct = default)
    {
        if (result.NeedsAdministrator || result.ServiceTooOld || result.Title is null)
            return Task.CompletedTask;

        return WindowsUpdateJournal.RecordAsync(
            journal,
            result.KbArticle ?? result.UpdateId,
            result.Title,
            result.Succeeded,
            result.Succeeded ? null : result.Message,
            ct);
    }

    // ---------------------------------------------------------------- install

    private static WindowsUpdateInstallResult Install(string updateId)
    {
        using var session = CreateSession();

        // The id is a canonical GUID, so it cannot break out of the quotes.
        using var result = Search(session, $"UpdateID='{updateId}' and IsInstalled=0");
        using var found = Get(result, SearchResultUpdates);
        if (GetInt(found, CollectionCount) == 0)
        {
            return new WindowsUpdateInstallResult(updateId, false, false,
                "Windows Update is no longer offering it; it may already be installed");
        }

        using var update = Item(found, 0);
        var info = Describe(update);
        var title = info.Title;

        // Some updates, drivers mostly, carry a licence that has to be accepted before they will
        // install. Windows' own Settings page accepts it the same way when you press Install.
        if (!GetBool(update, UpdateEulaAccepted))
            Check(Call(update, UpdateAcceptEula), "accept the update's licence");

        using var collection = CreateCollection();
        int index;
        Check(((delegate* unmanaged<nint, nint, int*, int>)Slot(collection, CollectionAdd))(collection, update, &index),
            "prepare the update");

        if (!GetBool(update, UpdateIsDownloaded))
        {
            using var downloader = Get(session, SessionCreateUpdateDownloader);
            Check(((delegate* unmanaged<nint, nint, int>)Slot(downloader, DownloaderPutUpdates))(downloader, collection),
                "prepare the download");
            using var downloaded = Get(downloader, DownloaderDownload);
            var code = GetInt(downloaded, DownloadResultResultCode);
            if (code is not (OrcSucceeded or OrcSucceededWithErrors))
            {
                var hr = GetInt(downloaded, DownloadResultHResult);
                return Failure(updateId, hr, $"the download of {title} did not complete") with
                {
                    Title = title,
                    KbArticle = info.KbArticle,
                };
            }
        }

        using var installer = Get(session, SessionCreateUpdateInstaller);
        Check(((delegate* unmanaged<nint, nint, int>)Slot(installer, InstallerPutUpdates))(installer, collection),
            "prepare the installation");
        using var installed = Get(installer, InstallerInstall);
        var resultCode = GetInt(installed, InstallResultResultCode);
        var reboot = GetBool(installed, InstallResultRebootRequired);

        if (resultCode is OrcSucceeded or OrcSucceededWithErrors)
        {
            return new WindowsUpdateInstallResult(updateId, true, reboot,
                reboot ? $"installed {title}; Windows needs a restart to finish" : $"installed {title}",
                Title: title, KbArticle: info.KbArticle);
        }

        return Failure(updateId, GetInt(installed, InstallResultHResult), $"{title} did not install") with
        {
            Title = title,
            KbArticle = info.KbArticle,
        };
    }

    private static WindowsUpdateInstallResult Failure(string updateId, int hresult, string what)
    {
        var needsAdmin = hresult is AccessDenied or PerMachineAccessDenied;
        var reason = Explain(hresult);
        return new WindowsUpdateInstallResult(updateId, false, false,
            reason is null ? $"{what} (0x{hresult:X8})" : $"{what}: {reason} (0x{hresult:X8})",
            hresult, needsAdmin);
    }

    /// <summary>The few result codes worth a sentence. Anything else is shown as its number, which is searchable.</summary>
    public static string? Explain(int hresult) => hresult switch
    {
        AccessDenied or PerMachineAccessDenied => "installing updates needs administrator rights",
        NameNotResolved => "Windows Update could not be reached",
        OperationInProgress => "Windows Update is already busy with something else",
        RebootInProgress => "Windows is waiting for a restart before it installs anything else",
        NoUpdate => "Windows Update is no longer offering it",
        0 => null,
        _ => null,
    };

    // ----------------------------------------------------------------- search

    private static Com Search(Com session, string criteria)
    {
        using var searcher = Get(session, SessionCreateUpdateSearcher);
        var text = SysAllocString(criteria);
        try
        {
            nint result;
            var hr = ((delegate* unmanaged<nint, nint, nint*, int>)Slot(searcher, SearcherSearch))(searcher, text, &result);
            if (hr < 0)
                throw new WindowsUpdateException(hr, SearchFailure(hr));

            var found = new Com(result);
            var code = GetInt(found, SearchResultResultCode);
            if (code is not (OrcSucceeded or OrcSucceededWithErrors))
            {
                found.Dispose();
                throw new WindowsUpdateException(0, "Windows Update did not finish the search");
            }

            return found;
        }
        finally
        {
            SysFreeString(text);
        }
    }

    private static string SearchFailure(int hresult)
        => Explain(hresult) is { } reason
            ? $"the search failed: {reason} (0x{hresult:X8})"
            : $"the search failed (0x{hresult:X8})";

    private static WindowsUpdateInfo Describe(Com update)
    {
        string? kb = null;
        using (var kbs = Get(update, UpdateKbArticleIds))
        {
            if (GetInt(kbs, StringsCount) > 0)
                kb = StringItem(kbs, 0) is { Length: > 0 } number ? "KB" + number : null;
        }

        string? classification = null;
        using (var categories = Get(update, UpdateCategories))
        {
            var count = GetInt(categories, CategoriesCount);
            for (var i = 0; i < count && classification is null; i++)
            {
                using var category = Item(categories, i, CategoriesItem);
                if (string.Equals(GetString(category, CategoryType), "UpdateClassification", StringComparison.OrdinalIgnoreCase))
                    classification = GetString(category, CategoryName);
            }
        }

        string id;
        using (var identity = Get(update, UpdateIdentity))
            id = GetString(identity, IdentityUpdateId) ?? "";

        decimal size;
        Check(((delegate* unmanaged<nint, decimal*, int>)Slot(update, UpdateMaxDownloadSize))(update, &size), "read the update's size");

        var severity = GetString(update, UpdateMsrcSeverity);
        return new WindowsUpdateInfo(
            id,
            GetString(update, UpdateTitle) ?? id,
            kb,
            classification,
            string.IsNullOrWhiteSpace(severity) ? null : severity,
            size <= 0 ? 0 : size >= long.MaxValue ? long.MaxValue : (long)size,
            GetBool(update, UpdateIsDownloaded),
            GetBool(update, UpdateIsMandatory),
            GetInt(update, UpdateType) == UtDriver,
            GetString(update, UpdateDescription) ?? "");
    }

    private static bool RebootPendingNow()
    {
        using var info = Create(ClsidSystemInformation, IidSystemInformation);
        return GetBool(info, SystemInfoRebootRequired);
    }

    // --------------------------------------------------------------- plumbing

    /// <summary>A COM pointer that is released once.</summary>
    private readonly struct Com(nint pointer) : IDisposable
    {
        public nint Pointer { get; } = pointer;

        public static implicit operator nint(Com com) => com.Pointer;

        public void Dispose()
        {
            if (Pointer != 0)
                ((delegate* unmanaged<nint, uint>)Slot(Pointer, Release))(Pointer);
        }
    }

    private static nint Slot(nint obj, int index) => (*(nint**)obj)[index];

    private static Com CreateSession()
    {
        var session = Create(ClsidUpdateSession, IidUpdateSession);
        var name = SysAllocString(ClientApplicationId);
        try
        {
            Check(((delegate* unmanaged<nint, nint, int>)Slot(session, SessionPutClientApplicationId))(session, name),
                "name this program to Windows Update");
        }
        catch
        {
            session.Dispose();
            throw;
        }
        finally
        {
            SysFreeString(name);
        }

        return session;
    }

    private static Com CreateCollection() => Create(ClsidUpdateCollection, IidUpdateCollection);

    private static Com Create(Guid clsid, Guid iid)
    {
        nint pointer;
        var hr = CoCreateInstance(&clsid, 0, ClsctxInprocServer | ClsctxLocalServer, &iid, &pointer);
        if (hr < 0)
            throw new WindowsUpdateException(hr, $"Windows Update is not available on this PC (0x{hr:X8})");
        return new Com(pointer);
    }

    private static Com Get(nint obj, int slot)
    {
        nint result;
        Check(((delegate* unmanaged<nint, nint*, int>)Slot(obj, slot))(obj, &result), "read from Windows Update");
        return new Com(result);
    }

    private static Com Item(nint collection, int index, int slot = CollectionItem)
    {
        nint result;
        Check(((delegate* unmanaged<nint, int, nint*, int>)Slot(collection, slot))(collection, index, &result),
            "read from Windows Update");
        return new Com(result);
    }

    private static int Call(nint obj, int slot) => ((delegate* unmanaged<nint, int>)Slot(obj, slot))(obj);

    private static int GetInt(nint obj, int slot)
    {
        int value;
        Check(((delegate* unmanaged<nint, int*, int>)Slot(obj, slot))(obj, &value), "read from Windows Update");
        return value;
    }

    private static bool GetBool(nint obj, int slot)
    {
        short value;
        Check(((delegate* unmanaged<nint, short*, int>)Slot(obj, slot))(obj, &value), "read from Windows Update");
        return value != 0;
    }

    private static string? GetString(nint obj, int slot)
    {
        nint bstr;
        Check(((delegate* unmanaged<nint, nint*, int>)Slot(obj, slot))(obj, &bstr), "read from Windows Update");
        return TakeString(bstr);
    }

    private static string? StringItem(nint strings, int index)
    {
        nint bstr;
        Check(((delegate* unmanaged<nint, int, nint*, int>)Slot(strings, StringsItem))(strings, index, &bstr),
            "read from Windows Update");
        return TakeString(bstr);
    }

    private static string? TakeString(nint bstr)
    {
        if (bstr == 0)
            return null;
        try
        {
            return new string((char*)bstr, 0, (int)SysStringLen(bstr));
        }
        finally
        {
            SysFreeString(bstr);
        }
    }

    private static void Check(int hr, string what)
    {
        if (hr < 0)
        {
            throw new WindowsUpdateException(hr, Explain(hr) is { } reason
                ? $"could not {what}: {reason} (0x{hr:X8})"
                : $"could not {what} (0x{hr:X8})");
        }
    }

    /// <summary>
    /// Runs on a new thread in the multithreaded apartment and hands back the result. The
    /// thread joins COM itself rather than relying on the runtime to have done it.
    /// </summary>
    private static Task<T> OnMtaThread<T>(Func<T> work)
    {
        var done = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            var hr = CoInitializeEx(0, CoinitMultithreaded);
            var initialised = hr >= 0;
            try
            {
                done.SetResult(work());
            }
            catch (Exception e)
            {
                done.SetException(e);
            }
            finally
            {
                if (initialised)
                    CoUninitialize();
            }
        })
        {
            IsBackground = true,
            Name = "Nostos Windows Update",
        };
        thread.Start();
        return done.Task;
    }

    private const uint ClsctxInprocServer = 0x1;
    private const uint ClsctxLocalServer = 0x4;
    private const uint CoinitMultithreaded = 0x0;

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(Guid* clsid, nint outer, uint context, Guid* iid, nint* result);

    [LibraryImport("ole32.dll")]
    private static partial int CoInitializeEx(nint reserved, uint coInit);

    [LibraryImport("ole32.dll")]
    private static partial void CoUninitialize();

    [LibraryImport("oleaut32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint SysAllocString(string text);

    [LibraryImport("oleaut32.dll")]
    private static partial void SysFreeString(nint bstr);

    [LibraryImport("oleaut32.dll")]
    private static partial uint SysStringLen(nint bstr);
}
