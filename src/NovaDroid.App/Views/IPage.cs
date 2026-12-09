namespace NovaDroid.App.Views;

/// <summary>A page is told when it becomes visible so it can refresh what it shows.</summary>
public interface IPage
{
    void Activated();
}
