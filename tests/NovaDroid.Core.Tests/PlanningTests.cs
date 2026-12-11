using System.Runtime.InteropServices;
using NovaDroid.Core.Config;
using NovaDroid.Core.Hardware;

namespace NovaDroid.Core.Tests;

public class PerformancePlannerTests
{
    [Fact]
    public void SmallMachinesGetTheLowProfile()
    {
        Assert.Equal(PerformanceProfile.Low, PerformancePlanner.Recommend(Fakes.Host(ramMb: 4096)));
        Assert.Equal(PerformanceProfile.Low, PerformancePlanner.Recommend(Fakes.Host(threads: 4)));
    }

    [Fact]
    public void OnlyStrongMachinesWithADiscreteGpuGetHigh()
    {
        Assert.Equal(PerformanceProfile.High, PerformancePlanner.Recommend(Fakes.Host(gpus: ["NVIDIA GeForce RTX 3060"])));
        Assert.Equal(PerformanceProfile.Balanced, PerformancePlanner.Recommend(Fakes.Host(gpus: ["Intel(R) Graphics"])));
        Assert.Equal(PerformanceProfile.Balanced, PerformancePlanner.Recommend(Fakes.Host(ramMb: 8192)));
    }

    [Fact]
    public void AutoFollowsTheRecommendation()
    {
        var plan = PerformancePlanner.Plan(Fakes.Instance(), Fakes.Host());
        Assert.Equal(PerformanceProfile.Balanced, plan.Profile);
        Assert.Equal((4, 3072, 1280, 720, 160), (plan.CpuCores, plan.RamMb, plan.Width, plan.Height, plan.Density));
    }

    [Fact]
    public void ExplicitProfilesIgnoreTheRecommendation()
    {
        var plan = PerformancePlanner.Plan(Fakes.Instance(i => i.Profile = PerformanceProfile.Low), Fakes.Host(gpus: ["NVIDIA GeForce RTX 4090"]));
        Assert.Equal((2, 2048, 960, 540), (plan.CpuCores, plan.RamMb, plan.Width, plan.Height));
    }

    [Theory]
    [InlineData(PerformanceProfile.Low)]
    [InlineData(PerformanceProfile.Balanced)]
    [InlineData(PerformanceProfile.High)]
    public void EveryProfileGivesALandscapeTabletScreen(PerformanceProfile profile)
    {
        var plan = PerformancePlanner.Plan(Fakes.Instance(i => i.Profile = profile), Fakes.Host());
        Assert.True(plan.Width > plan.Height);
        // Android uses its tablet layout from 600dp on the short side.
        Assert.True(plan.Height * 160 / plan.Density >= 600);
    }

    [Fact]
    public void OverridesAreClampedToWhatThePcCanSpare()
    {
        var host = Fakes.Host(threads: 12, ramMb: 16384);
        var greedy = PerformancePlanner.Plan(Fakes.Instance(i => { i.CpuCores = 64; i.RamMb = 999_999; i.Width = 10; i.Height = 99_999; i.Density = 5; }), host);
        Assert.Equal(10, greedy.CpuCores);              // two threads stay free for Windows
        Assert.Equal(8192, greedy.RamMb);               // never more than half of the memory
        Assert.Equal(320, greedy.Width);
        Assert.Equal(3840, greedy.Height);
        Assert.Equal(120, greedy.Density);

        var tiny = PerformancePlanner.Plan(Fakes.Instance(i => { i.CpuCores = 0; i.RamMb = 100; }), host);
        Assert.Equal(1, tiny.CpuCores);
        Assert.Equal(PerformancePlanner.MinimumRamMb, tiny.RamMb);
    }

    [Theory]
    [InlineData(1, 1)]
    [InlineData(2, 1)]
    [InlineData(4, 2)]
    [InlineData(12, 10)]
    public void ThreadsAreLeftForWindows(int threads, int expected) =>
        Assert.Equal(expected, PerformancePlanner.MaxCores(Fakes.Host(threads: threads)));

    [Theory]
    [InlineData(16384, 8192)]
    [InlineData(8192, 4096)]
    [InlineData(6144, 2048)]
    [InlineData(4096, 2048)]
    public void MemoryAlwaysLeavesRoomForWindows(long totalMb, int expected) =>
        Assert.Equal(expected, PerformancePlanner.MaxRamMb(Fakes.Host(ramMb: totalMb)));

    [Fact]
    public void WarningsExplainRealProblems()
    {
        var hardware = PerformancePlanner.Plan(Fakes.Instance(), Fakes.Host());
        Assert.Empty(PerformancePlanner.Warnings(hardware, Fakes.Host()));
        Assert.Single(PerformancePlanner.Warnings(hardware, Fakes.Host(battery: true)), w => w.Contains("battery"));
        Assert.Single(PerformancePlanner.Warnings(hardware, Fakes.Host(freeMb: 1500)), w => w.Contains("free right now"));
        Assert.Contains(PerformancePlanner.Warnings(hardware, Fakes.Host(ramMb: 4096)), w => w.Contains("4 GB of RAM"));
    }
}

public class HostInfoTests
{
    [Theory]
    [InlineData("NVIDIA GeForce RTX 3060", true)]
    [InlineData("AMD Radeon RX 6600", true)]
    [InlineData("Intel(R) Arc(TM) A370M Graphics", true)]
    [InlineData("Intel(R) Graphics", false)]
    [InlineData("AMD Radeon(TM) Graphics", false)]
    public void IntegratedAndDiscreteGpusAreTold(string name, bool discrete) =>
        Assert.Equal(discrete, Fakes.Host(gpus: [name]).HasDiscreteGpu);

    [Fact]
    public void OnlyX64IsSupportedByTheEngine()
    {
        Assert.True(Fakes.Host().IsEngineSupported);
        Assert.False(Fakes.Host(architecture: Architecture.Arm64).IsEngineSupported);
    }

    [Fact]
    public void EveryVirtualizationStateHasAnExplanation()
    {
        foreach (var state in Enum.GetValues<VirtualizationState>())
            Assert.False(string.IsNullOrWhiteSpace(HostInfo.DescribeVirtualization(state)));
        Assert.Contains("never changes Windows settings", HostInfo.DescribeVirtualization(VirtualizationState.FeatureDisabled));
    }

    [Fact]
    public void MemoryIsReadFromWindows()
    {
        var (total, available) = HostInfo.Memory();
        Assert.True(total > 0);
        Assert.InRange(available, 1, total);
    }
}
