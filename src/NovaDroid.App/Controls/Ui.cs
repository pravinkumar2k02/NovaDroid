using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Presenters;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform.Storage;
using NovaDroid.Core;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Controls;

/// <summary>Small builders so pages stay short and consistent.</summary>
public static class Ui
{
    public static TextBlock Title(string text) => new() { Text = text, Classes = { "title" } };
    public static TextBlock Heading(string text) => new() { Text = text, Classes = { "heading" } };
    public static TextBlock Muted(string text) => new() { Text = text, Classes = { "muted" } };
    public static TextBlock Body(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    public static TextBlock Icon(string glyph, double size = 16) => new() { Text = glyph, Classes = { "icon" }, FontSize = size };

    public static Button Button(string text, Action click, bool accent = false)
    {
        var button = new Button { Content = text };
        if (accent) button.Classes.Add("accent");
        button.Click += (_, _) => click();
        return button;
    }

    public static StackPanel Column(double spacing, params Control?[] children)
    {
        var panel = new StackPanel { Spacing = spacing };
        foreach (var child in children)
            if (child is not null) panel.Children.Add(child);
        return panel;
    }

    public static StackPanel Row(double spacing, params Control?[] children)
    {
        var panel = Column(spacing, children);
        panel.Orientation = Orientation.Horizontal;
        return panel;
    }

    public static WrapPanel Wrap(params Control[] children)
    {
        var panel = new WrapPanel { ItemSpacing = 8, LineSpacing = 8 };
        foreach (var child in children) panel.Children.Add(child);
        return panel;
    }

    public static Border Card(Control content) => new() { Classes = { "card" }, Child = content };

    /// <summary>A scrolling page with a title.</summary>
    public static ScrollViewer Page(string title, string? subtitle, params Control?[] sections)
    {
        var column = Column(14, Title(title), subtitle is null ? null : Muted(subtitle));
        foreach (var section in sections)
            if (section is not null) column.Children.Add(section);
        column.Margin = new Thickness(28, 22);
        column.MaxWidth = 900;
        column.HorizontalAlignment = HorizontalAlignment.Stretch;
        return new ScrollViewer { Content = column };
    }

    /// <summary>A label on the left, a control on the right.</summary>
    public static Grid Field(string label, Control control, string? hint = null)
    {
        var grid = new Grid { ColumnDefinitions = new ColumnDefinitions("220,*"), ColumnSpacing = 12 };
        var caption = Column(2, Body(label), hint is null ? null : Muted(hint));
        caption.VerticalAlignment = VerticalAlignment.Center;
        grid.Children.Add(caption);
        Grid.SetColumn(control, 1);
        control.HorizontalAlignment = HorizontalAlignment.Left;
        control.VerticalAlignment = VerticalAlignment.Center;
        grid.Children.Add(control);
        return grid;
    }

    public static async Task<bool> ConfirmAsync(Visual owner, string title, string message, string confirm = "OK", string? cancel = "Cancel")
    {
        if (TopLevel.GetTopLevel(owner) is not Window window) return false;
        var dialog = new Window
        {
            Title = title,
            Width = 460,
            SizeToContent = SizeToContent.Height,
            CanResize = false,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
        };
        var yes = Button(confirm, () => dialog.Close(true), accent: true);
        yes.IsDefault = true;
        var buttons = Row(8, yes);
        if (cancel is not null)
        {
            var no = Button(cancel, () => dialog.Close(false));
            no.IsCancel = true;
            buttons.Children.Add(no);
        }

        buttons.HorizontalAlignment = HorizontalAlignment.Right;
        var body = Column(16, Heading(title), new ScrollViewer { MaxHeight = 340, Content = Body(message) }, buttons);
        body.Margin = new Thickness(22);
        dialog.Content = body;
        return await dialog.ShowDialog<bool?>(window) == true;
    }

    /// <summary>Asks for one line of text; null when cancelled.</summary>
    public static async Task<string?> PromptAsync(Visual owner, string title, string initial, string confirm = "OK")
    {
        if (TopLevel.GetTopLevel(owner) is not Window window) return null;
        var dialog = new Window
        {
            Title = title,
            Width = 420,
            SizeToContent = SizeToContent.Height,
            CanResize = false,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
        };
        var input = new TextBox { Text = initial, MaxLength = 60 };
        var yes = Button(confirm, () => dialog.Close(input.Text ?? ""), accent: true);
        yes.IsDefault = true;
        var no = Button("Cancel", () => dialog.Close(null));
        no.IsCancel = true;
        var buttons = Row(8, yes, no);
        buttons.HorizontalAlignment = HorizontalAlignment.Right;
        var body = Column(16, Heading(title), input, buttons);
        body.Margin = new Thickness(22);
        dialog.Content = body;
        dialog.Opened += (_, _) => { input.Focus(); input.SelectAll(); };
        return await dialog.ShowDialog<string?>(window);
    }

    public static Task MessageAsync(Visual owner, string title, string message) =>
        ConfirmAsync(owner, title, message, "OK", cancel: null);

    public static async Task<IReadOnlyList<string>> PickFilesAsync(Visual owner, string title, string typeName, params string[] patterns)
    {
        if (TopLevel.GetTopLevel(owner) is not { } top) return [];
        var files = await top.StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            Title = title,
            AllowMultiple = true,
            FileTypeFilter = patterns.Length == 0 ? null : [new FilePickerFileType(typeName) { Patterns = patterns }],
        });
        return files.Select(f => f.TryGetLocalPath()).OfType<string>().ToList();
    }

    public static void OpenFolder(string path)
    {
        Directory.CreateDirectory(path);
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe")
            {
                ArgumentList = { path },
                UseShellExecute = false,
            });
        }
        catch (System.ComponentModel.Win32Exception ex)
        {
            Log.Warn("ui", "Explorer could not be opened", ex);
        }
    }

    /// <summary>Runs an action from a button and turns any failure into a readable message.</summary>
    public static async Task GuardAsync(Visual owner, Func<Task> action)
    {
        try
        {
            await action();
        }
        catch (OperationCanceledException) { }
        catch (NovaDroidException ex)
        {
            Log.Warn("ui", ex.Message, ex);
            await MessageAsync(owner, "That did not work", ex.FullMessage);
        }
        catch (Exception ex)
        {
            Log.Error("ui", "An action failed", ex);
            await MessageAsync(owner, "That did not work", ex.Message + "\n\nDetails are in the logs folder.");
        }
    }

    public static string Size(long bytes) => bytes switch
    {
        >= 1_000_000_000 => $"{bytes / 1e9:0.00} GB",
        >= 1_000_000 => $"{bytes / 1e6:0.0} MB",
        >= 1_000 => $"{bytes / 1e3:0} KB",
        _ => $"{bytes} B",
    };
}
