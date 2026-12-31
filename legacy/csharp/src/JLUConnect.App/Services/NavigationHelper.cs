namespace JLUConnect.App.Services;

public interface INavigationHelper
{
    void NavigateTo(Type pageType);
}

public sealed class NavigationHelper : INavigationHelper
{
    private Action<Type>? _navigate;

    public void Attach(Action<Type> navigate) => _navigate = navigate;
    public void Detach() => _navigate = null;
    public void NavigateTo(Type pageType) => _navigate?.Invoke(pageType);
}
