using NovaDroid.Core.Control;
using NovaDroid.Core.Input;

namespace NovaDroid.Core.Tests;

public class ScreenMapperTests
{
    [Fact]
    public void PictureIsCentredWithoutDistortion()
    {
        var area = ScreenMapper.Fit(1000, 500, 720, 1280);
        Assert.Equal(500, area.Height, 3);
        Assert.Equal(281.25, area.Width, 3);
        Assert.Equal(359.375, area.X, 3);
        Assert.Equal(0, area.Y, 3);
        Assert.Equal((0.0, 0.0, 0.0, 0.0), ScreenMapper.Fit(0, 500, 720, 1280));
    }

    [Fact]
    public void PointerMapsToPictureAndBlackBarsAreOutside()
    {
        var centre = ScreenMapper.ToPicture(500, 250, 1000, 500, 720, 1280, out var inside);
        Assert.True(inside);
        Assert.Equal((360, 640), centre);

        var bar = ScreenMapper.ToPicture(10, 250, 1000, 500, 720, 1280, out inside);
        Assert.False(inside);
        Assert.Equal(0, bar.X);   // clamped to the nearest edge so a drag can leave and return

        var far = ScreenMapper.ToPicture(5000, 5000, 1000, 500, 720, 1280, out _);
        Assert.Equal((719, 1279), far);
    }

    [Fact]
    public void PortraitNeedsNoTurning() =>
        Assert.Equal((123, 456), ScreenMapper.ToPanel(123, 456, 0, 720, 1280));

    [Fact]
    public void LandscapeMatchesWhatWasMeasuredOnTheEngine()
    {
        // Measured: panel (200,600) arrived in a landscape app at display (600,520), within one pixel.
        Assert.Equal((199, 600), ScreenMapper.ToPanel(600, 520, 1, 720, 1280));
    }

    [Theory]
    [InlineData(1, 1280, 720)]
    [InlineData(3, 1280, 720)]
    [InlineData(2, 720, 1280)]
    public void EveryCornerOfTheTurnedPictureLandsOnADistinctPanelCorner(int rotation, int width, int height)
    {
        var corners = new[] { (0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1) };
        var mapped = corners.Select(c => ScreenMapper.ToPanel(c.Item1, c.Item2, rotation, 720, 1280)).ToHashSet();
        Assert.Equal(4, mapped.Count);
        Assert.All(mapped, p => Assert.True(p.X is 0 or 719 && p.Y is 0 or 1279, $"{p} is not a panel corner"));
    }

    [Fact]
    public void TouchKeepsItsIdentityAndState()
    {
        var mapped = ScreenMapper.ToPanel(new TouchPoint(3, 600, 520, true), 1, 720, 1280);
        Assert.Equal(3, mapped.Id);
        Assert.True(mapped.Down);
        Assert.Equal((199, 600), (mapped.X, mapped.Y));
    }
}

public class ScrollGestureTests
{
    private static (ScrollGesture Gesture, List<TouchPoint> Sent) Make()
    {
        var sent = new List<TouchPoint>();
        return (new ScrollGesture(7, sent.Add), sent);
    }

    [Fact]
    public void FirstNotchPutsAFingerDownThenDragsIt()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 640, 0, 1, 720, 1280);
        Assert.True(gesture.Active);
        Assert.Equal(new TouchPoint(7, 360, 640, true), sent[0]);
        Assert.Equal(new TouchPoint(7, 360, 742, true), sent[^1]);   // 8% of 1280 pixels, towards the bottom
        Assert.All(sent, p => Assert.True(p.Down && p.Id == 7));
    }

    [Fact]
    public void NegativeNotchesMoveTheFingerUp()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 640, 0, -1, 720, 1280);
        Assert.True(sent[^1].Y < 640);
    }

    [Fact]
    public void EndLiftsTheFingerOnceAtTheLastPosition()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 640, 0, 1, 720, 1280);
        gesture.End();
        gesture.End();
        Assert.False(gesture.Active);
        Assert.Single(sent, p => !p.Down);
        Assert.Equal(new TouchPoint(7, 360, 742, false), sent[^1]);
    }

    [Fact]
    public void FurtherNotchesContinueTheSameDrag()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 640, 0, 1, 720, 1280);
        gesture.Scroll(100, 100, 0, 1, 720, 1280);   // the pointer position no longer matters
        Assert.DoesNotContain(sent, p => !p.Down);
        Assert.Equal(1, sent.Count(p => p == new TouchPoint(7, 360, 640, true)));
        Assert.True(sent[^1].Y > 742);
    }

    [Fact]
    public void ADragThatWouldLeaveTheScreenIsRestartedFromThePointer()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 1250, 0, 1, 720, 1280);
        gesture.Scroll(360, 600, 0, 1, 720, 1280);
        var lift = sent.FindIndex(p => !p.Down);
        Assert.True(lift > 0);
        Assert.Equal(new TouchPoint(7, 360, 600, true), sent[lift + 1]);
        Assert.All(sent, p => Assert.InRange(p.Y, 0, 1279));
    }

    [Fact]
    public void NoMovementSendsNothing()
    {
        var (gesture, sent) = Make();
        gesture.Scroll(360, 640, 0, 0, 720, 1280);
        gesture.Scroll(360, 640, 1, 1, 0, 0);
        Assert.Empty(sent);
        Assert.False(gesture.Active);
    }
}

public class KeyMapTests
{
    private static (KeyMapEngine Engine, List<TouchPoint> Sent) Make(KeyMapProfile? profile = null)
    {
        var sent = new List<TouchPoint>();
        return (new KeyMapEngine(profile ?? KeyMapProfile.GamePreset(), sent.Add, () => (1000, 1000)), sent);
    }

    [Fact]
    public void TapHoldsAFingerForAsLongAsTheKeyIsHeld()
    {
        var (engine, sent) = Make();
        Assert.True(engine.KeyDown("Space"));
        engine.KeyDown("Space");   // Windows auto-repeat
        Assert.Equal(new[] { new TouchPoint(1, 850, 750, true) }, sent);
        Assert.True(engine.KeyUp("Space"));
        Assert.Equal(new TouchPoint(1, 850, 750, false), sent[^1]);
    }

    [Fact]
    public void UnmappedKeysAreLeftAlone()
    {
        var (engine, sent) = Make();
        Assert.False(engine.IsMapped("Q"));
        Assert.False(engine.KeyDown("Q"));
        Assert.False(engine.KeyUp("Q"));
        Assert.Empty(sent);
    }

    [Fact]
    public void JoystickKeysPushTheStickInTheirDirection()
    {
        var (engine, sent) = Make();
        engine.KeyDown("D");
        Assert.Equal(new TouchPoint(0, 180, 720, true), sent[0]);        // finger goes down at the stick's centre
        Assert.Equal(new TouchPoint(0, 300, 720, true), sent[^1]);       // then 12% of the screen to the right

        engine.KeyDown("W");
        Assert.Equal(new TouchPoint(0, 265, 635, true), sent[^1]);       // diagonal, same reach

        engine.KeyUp("D");
        Assert.Equal(new TouchPoint(0, 180, 600, true), sent[^1]);       // only up remains

        engine.KeyUp("W");
        Assert.Equal(new TouchPoint(0, 180, 600, false), sent[^1]);      // stick released
    }

    [Fact]
    public void SwipeFlicksFromTheSpotInOneKeyPress()
    {
        var profile = new KeyMapProfile
        {
            Bindings = [new KeyBinding { Kind = BindingKind.Swipe, Key = "Q", X = 0.5, Y = 0.6, SwipeX = 0, SwipeY = -0.2 }],
        };
        var (engine, sent) = Make(profile);
        engine.KeyDown("Q");
        Assert.Equal(8, sent.Count);
        Assert.Equal(new TouchPoint(0, 500, 600, true), sent[0]);
        Assert.Equal(new TouchPoint(0, 500, 400, false), sent[^1]);
        Assert.True(sent.Zip(sent.Skip(1)).All(pair => pair.Second.Y <= pair.First.Y));
    }

    [Fact]
    public void MouseLookOnlyRunsWhenEnabledAndKeepsTurningAtTheEdge()
    {
        var disabled = Make();
        disabled.Engine.StartMouseLook();
        Assert.Empty(disabled.Sent);

        var profile = KeyMapProfile.GamePreset();
        profile.MouseLook.Enabled = true;
        var (engine, sent) = Make(profile);
        engine.StartMouseLook();
        Assert.True(engine.MouseLookActive);
        Assert.Equal(new TouchPoint(9, 700, 500, true), sent[0]);

        engine.MouseMove(0.05, 0);
        Assert.Equal(new TouchPoint(9, 750, 500, true), sent[^1]);

        sent.Clear();
        engine.MouseMove(0.3, 0);   // far enough that the finger is lifted and put back in the middle
        Assert.Contains(sent, p => !p.Down);
        Assert.Equal(new TouchPoint(9, 700, 500, true), sent[^1]);

        engine.StopMouseLook();
        Assert.False(engine.MouseLookActive);
        Assert.False(sent[^1].Down);
    }

    [Fact]
    public void ReleaseAllLiftsEveryFinger()
    {
        var profile = KeyMapProfile.GamePreset();
        profile.MouseLook.Enabled = true;
        var (engine, sent) = Make(profile);
        engine.KeyDown("Space");
        engine.KeyDown("D");
        engine.StartMouseLook();
        sent.Clear();

        engine.ReleaseAll();
        Assert.Equal(new[] { 0, 1, 9 }, sent.Where(p => !p.Down).Select(p => p.Id).Order().ToArray());
        Assert.False(engine.MouseLookActive);

        sent.Clear();
        engine.KeyDown("Space");   // a clean slate: not mistaken for auto-repeat
        Assert.Single(sent);
    }

    [Fact]
    public void OnlyNineFingersCanBeBound()
    {
        var profile = new KeyMapProfile
        {
            Bindings = Enumerable.Range(0, 10).Select(i => new KeyBinding { Kind = BindingKind.Tap, Key = "F" + i }).ToList(),
        };
        var (engine, _) = Make(profile);
        Assert.True(engine.IsMapped("F8"));
        Assert.False(engine.IsMapped("F9"));
    }

    [Fact]
    public void ProfilesSurviveSavingAndLoading()
    {
        using var temp = new TempFolder();
        var file = temp.Combine("maps", "nova1.json");
        var profile = KeyMapProfile.GamePreset();
        profile.MouseLook.Enabled = true;
        profile.MouseLook.Sensitivity = 2.5;
        profile.Bindings.Add(new KeyBinding { Kind = BindingKind.Swipe, Key = "Q", SwipeX = 0.1, SwipeY = -0.3 });
        profile.Save(file);

        var loaded = KeyMapProfile.Load(file);
        Assert.Equal(3, loaded.Bindings.Count);
        Assert.Equal(BindingKind.Swipe, loaded.Bindings[2].Kind);
        Assert.Equal(-0.3, loaded.Bindings[2].SwipeY);
        Assert.True(loaded.MouseLook.Enabled);
        Assert.Equal(2.5, loaded.MouseLook.Sensitivity);
        Assert.Contains("\"kind\": \"Swipe\"", File.ReadAllText(file));
    }

    [Fact]
    public void AMissingProfileFallsBackToThePreset()
    {
        using var temp = new TempFolder();
        Assert.Equal(2, KeyMapProfile.Load(temp.Combine("none.json")).Bindings.Count);
    }
}
