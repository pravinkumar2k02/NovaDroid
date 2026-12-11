using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using NovaDroid.App.Controls;
using NovaDroid.Core;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Runtime;

namespace NovaDroid.App.Views;

/// <summary>
/// First run: check the PC, pick an Android image, read and accept Google's licence, download.
/// Opening the page reads Google's list of versions; nothing is downloaded until the user asks.
/// </summary>
public sealed class SetupPage : UserControl, IPage
{
    private readonly MainWindow _owner;
    private readonly StackPanel _hardware = Ui.Column(4);
    private readonly ComboBox _version = new() { MinWidth = 240 };
    private readonly StackPanel _images = Ui.Column(10);
    private readonly TextBlock _listStatus = Ui.Muted("");
    private readonly TextBox _licenseText = new()
    {
        IsReadOnly = true, AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, Height = 220,
        PlaceholderText = "Press 'Show licence' to read Google's terms.",
    };
    private readonly CheckBox _accept = new() { Content = "I have read the licence and I accept it", IsEnabled = false };
    private readonly Button _showLicense;
    private readonly Button _install;
    private readonly Button _cancel;
    private readonly ProgressBar _progress = new() { Maximum = 1, IsVisible = false };
    private readonly TextBlock _status = Ui.Muted("");
    private readonly TextBlock _destination = Ui.Muted("");
    private IReadOnlyList<LicenseText> _licenses = [];
    private string _imageId;
    private bool _fillingVersions;
    private bool _userChose;
    private DateTime _listChecked = DateTime.MinValue;
    private CancellationTokenSource? _work;

    public SetupPage(MainWindow owner)
    {
        _owner = owner;
        _imageId = DefaultImageId();
        _version.SelectionChanged += (_, _) => OnVersionChanged();
        _showLicense = Ui.Button("Show licence", () => _ = ShowLicenseAsync());
        _install = Ui.Button("Download and install", () => _ = InstallAsync(), accent: true);
        _cancel = Ui.Button("Cancel", () => _work?.Cancel());
        _cancel.IsVisible = false;
        _accept.IsCheckedChanged += (_, _) => UpdateButtons();

        var licenseNote = Ui.Body(
            "NovaDroid does not include the Android engine or Android itself. Your PC downloads them directly from Google, " +
            "under Google's licence terms (some Android versions have their own). Read them: the Android SDK licence grants " +
            "use of these files for developing applications for compatible implementations of Android, and does not allow " +
            "passing them on to others.");

        Content = Ui.Page("Set up NovaDroid", "One download, kept entirely inside this folder.",
            Ui.Card(Ui.Column(8, Ui.Heading("1. This PC"), _hardware)),
            Ui.Card(Ui.Column(10, Ui.Heading("2. Choose Android"), Ui.Field("Android version", _version), _images, _listStatus)),
            Ui.Card(Ui.Column(10, Ui.Heading("3. Licence"), licenseNote, Ui.Wrap(_showLicense), _licenseText, _accept)),
            Ui.Card(Ui.Column(10, Ui.Heading("4. Download"), _destination, Ui.Wrap(_install, _cancel), _progress, _status)));

        BuildVersions();
        BuildImages();
    }

    public void Activated()
    {
        if (_work is not null) return;
        AppServices.RefreshHost();
        AppServices.RefreshImages();
        BuildHardware();
        BuildVersions();
        BuildImages();
        UpdateButtons();
        _ = CheckForNewVersionsAsync();
    }

    /// <summary>Something already downloaded, otherwise the newest version that comes as plain Android.</summary>
    private static string DefaultImageId()
    {
        var images = AppServices.Manifest.Images;
        return (images.FirstOrDefault(i => i.IsInstalled(AppServices.Layout))
                ?? images.FirstOrDefault(i => i.Id.Contains(";default;"))
                ?? images[0]).Id;
    }

    private async Task CheckForNewVersionsAsync()
    {
        if (DateTime.UtcNow - _listChecked < TimeSpan.FromHours(1)) return;
        _listChecked = DateTime.UtcNow;
        _listStatus.Text = "Checking Google for new Android versions…";
        try
        {
            await AppServices.UpdateImageListAsync();
            _listStatus.Text = "This is Google's current list. New versions appear here when Google releases them.";
            if (_work is not null) return;
            if (!_userChose) _imageId = DefaultImageId();
            BuildVersions();
            BuildImages();
            UpdateButtons();
        }
        catch (Exception ex)
        {
            Log.Warn("setup", "The list of Android versions could not be refreshed", ex);
            _listStatus.Text = "Google's list could not be reached, so the newest versions may be missing.";
            _listChecked = DateTime.MinValue;
        }
    }

    private void BuildHardware()
    {
        var host = AppServices.Host;
        _hardware.Children.Clear();
        _hardware.Children.Add(Ui.Body($"{host.CpuName} ({host.LogicalProcessors} threads), {host.TotalRamMb / 1024.0:0.#} GB RAM"));
        _hardware.Children.Add(Ui.Body($"{string.Join(", ", host.Gpus)} · {host.WindowsVersion} · {host.Architecture}"));
        _hardware.Children.Add(Ui.Body($"{host.FreeDiskGb:0.0} GB free on this drive"));
        _hardware.Children.Add(Ui.Body(HostInfo.DescribeVirtualization(host.Virtualization)));
        _hardware.Children.Add(Ui.Muted($"Recommended performance profile: {PerformancePlanner.Recommend(host)}"));
        if (!host.IsEngineSupported)
            _hardware.Children.Add(Warning("This processor architecture is not supported: Google's engine only runs on 64-bit Intel and AMD Windows."));
        foreach (var warning in AppServices.Layout.LocationWarnings()) _hardware.Children.Add(Warning(warning));
    }

    private TextBlock Warning(string text) => new()
    {
        Text = text,
        TextWrapping = TextWrapping.Wrap,
        [!TextBlock.ForegroundProperty] = this.GetResourceObservable("NovaWarn").ToBinding(),
    };

    private RuntimePackage Chosen => AppServices.Manifest.Images.First(i => i.Id == _imageId);

    private void BuildVersions()
    {
        _fillingVersions = true;
        _version.Items.Clear();
        foreach (var group in AppServices.Manifest.Images.GroupBy(i => i.Version))
        {
            var installed = group.Any(i => i.IsInstalled(AppServices.Layout));
            var item = new ComboBoxItem { Content = $"Android {group.Key}" + (installed ? "  (installed)" : ""), Tag = group.Key };
            _version.Items.Add(item);
            if (group.Key == Chosen.Version) _version.SelectedItem = item;
        }

        _fillingVersions = false;
    }

    private void OnVersionChanged()
    {
        if (_fillingVersions || _version.SelectedItem is not ComboBoxItem { Tag: string version } || version == Chosen.Version) return;
        // Keep the same kind of image (AOSP, Google APIs, Google Play) when the version changes.
        var flavor = _imageId.Split(';')[2];
        var choices = AppServices.Manifest.Images.Where(i => i.Version == version).ToList();
        Choose((choices.FirstOrDefault(i => i.Id.Split(';')[2] == flavor) ?? choices[0]).Id);
        BuildImages();
    }

    private void Choose(string imageId)
    {
        _userChose = true;
        _imageId = imageId;
        _licenses = [];
        _licenseText.Text = "";
        _status.Text = "";
        _accept.IsChecked = false;
        UpdateButtons();
    }

    private void BuildImages()
    {
        _images.Children.Clear();
        foreach (var image in AppServices.Manifest.Images.Where(i => i.Version == Chosen.Version))
        {
            var installed = image.IsInstalled(AppServices.Layout);
            var option = new RadioButton
            {
                GroupName = "setup-image",
                IsChecked = image.Id == _imageId,
                Content = Ui.Column(2,
                    new TextBlock { Text = image.Name + (installed ? "  (installed)" : $"  ·  {Ui.Size(image.Size)} download"), FontWeight = FontWeight.SemiBold },
                    new TextBlock { Text = image.Description, TextWrapping = TextWrapping.Wrap, MaxWidth = 700, Classes = { "muted" } }),
            };
            option.IsCheckedChanged += (_, _) =>
            {
                if (option.IsChecked != true || _imageId == image.Id) return;
                Choose(image.Id);
            };
            _images.Children.Add(option);
        }
    }

    private IReadOnlyList<RuntimePackage> Missing() => AppServices.Manifest.Missing(AppServices.Layout, _imageId);

    private void UpdateButtons()
    {
        var missing = Missing();
        var busy = _work is not null;
        var nothingToDownload = missing.Count == 0;
        _accept.IsEnabled = !busy && _licenses.Count > 0;
        _showLicense.IsEnabled = !busy && !nothingToDownload;
        _install.IsEnabled = !busy && (nothingToDownload || (_licenses.Count > 0 && _accept.IsChecked == true));
        _install.Content = nothingToDownload ? "Create an Android instance" : "Download and install";
        _cancel.IsVisible = busy;
        _images.IsEnabled = !busy;
        _version.IsEnabled = !busy;

        var drive = Path.GetPathRoot(AppServices.Layout.Root);
        _destination.Text = nothingToDownload
            ? "Everything needed for this choice is already here."
            : $"Downloads {Ui.Size(missing.Sum(p => p.Size))} into {AppServices.Layout.Root} (drive {drive}). " +
              $"Allow about {Ui.Size(RuntimeInstaller.RequiredDiskBytes(missing))} of free space while unpacking.";
    }

    private async Task ShowLicenseAsync()
    {
        _showLicense.IsEnabled = false;
        _status.Text = "Fetching the licence from Google…";
        try
        {
            var installer = new RuntimeInstaller(AppServices.Layout, AppServices.Manifest);
            var missing = Missing();
            _licenses = await Task.Run(() => installer.FetchLicensesAsync(missing, CancellationToken.None));
            _licenseText.Text = string.Join("\n\n————\n\n", _licenses.Select(l => $"[{l.Id}]\n\n{l.Text}"));
            _accept.IsChecked = _licenses.All(l => RuntimeInstaller.IsAccepted(AppServices.Settings, l));
            _status.Text = "";
        }
        catch (Exception ex)
        {
            Log.Warn("setup", "The licence could not be fetched", ex);
            _status.Text = ex is NovaDroidException nova ? nova.FullMessage : ex.Message;
        }
        finally
        {
            UpdateButtons();
        }
    }

    private async Task InstallAsync()
    {
        var missing = Missing();
        _work = new CancellationTokenSource();
        UpdateButtons();
        try
        {
            if (missing.Count > 0)
            {
                foreach (var license in _licenses) RuntimeInstaller.Accept(AppServices.Settings, license);
                AppServices.SaveSettings();

                _progress.IsVisible = true;
                _progress.Value = 0;
                var progress = new Progress<InstallProgress>(Report);
                var installer = new RuntimeInstaller(AppServices.Layout, AppServices.Manifest);
                var token = _work.Token;
                var licenses = _licenses;
                await Task.Run(() => installer.InstallAsync(missing, AppServices.Settings, licenses, progress, token), token);
            }

            AppServices.RefreshImages();
            var instance = AppServices.Instances.Instances.FirstOrDefault(i => i.ImageId == _imageId);
            if (instance is null)
            {
                var image = AppServices.Images.FirstOrDefault(i => i.Id == _imageId)
                            ?? throw new NovaDroidException("The downloaded image could not be read.", "Try the download again.");
                var number = AppServices.Instances.Instances.Count + 1;
                instance = AppServices.Instances.Create(number == 1 ? image.DisplayName : $"{image.DisplayName} {number}", _imageId);
            }

            _status.Text = "Ready.";
            AppServices.Select(instance);
            _owner.ShowHome();
            _owner.Toast("Setup finished. Press 'Start Android'.");
        }
        catch (OperationCanceledException)
        {
            _status.Text = "Cancelled. A partial download is kept and resumed next time.";
        }
        catch (Exception ex)
        {
            Log.Error("setup", "Setup failed", ex);
            _status.Text = ex is NovaDroidException nova ? nova.FullMessage : ex.Message;
        }
        finally
        {
            _work?.Dispose();
            _work = null;
            _progress.IsVisible = false;
            UpdateButtons();
        }
    }

    private void Report(InstallProgress p)
    {
        _progress.Value = p.Total > 0 ? (double)p.Completed / p.Total : 0;
        var what = p.Stage switch
        {
            InstallStage.Downloading => $"Downloading {Ui.Size(p.Completed)} of {Ui.Size(p.Total)}",
            InstallStage.Verifying => "Checking the download",
            InstallStage.Extracting => "Unpacking",
            _ => "Done",
        };
        _status.Text = $"Package {p.Index + 1} of {p.Count}: {p.Package.Name}. {what}.";
    }
}
