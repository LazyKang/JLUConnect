using System.Windows;
using JLUConnect.App.Services;
using JLUConnect.App.ViewModels;
using Microsoft.Extensions.DependencyInjection;
using Wpf.Ui;
using Wpf.Ui.Abstractions;
using Wpf.Ui.Controls;

namespace JLUConnect.App.Views;

public partial class MainWindow : FluentWindow
{
    private readonly IServiceProvider _scopedProvider;
    private readonly ShellViewModel _shellVm;
    private readonly HomeViewModel _homeVm;
    private readonly NavigationHelper _navHelper;

    public MainWindow(
        IServiceProvider scopedProvider,
        ShellViewModel shellVm,
        HomeViewModel homeVm,
        NavigationHelper navHelper,
        ISnackbarService snackbarService)
    {
        _scopedProvider = scopedProvider;
        _shellVm = shellVm;
        _homeVm = homeVm;
        _navHelper = navHelper;

        InitializeComponent();
        DataContext = _shellVm;

        snackbarService.SetSnackbarPresenter(RootSnackbarPresenter);
        RootNavigation.SetPageProviderService(new ScopedPageProvider(_scopedProvider));
        _navHelper.Attach(type => RootNavigation.Navigate(type));
        Loaded += OnLoaded;
    }

    private Type _initialPage = typeof(HomePage);

    public void NavigateTo(Type page)
    {
        if (IsLoaded) RootNavigation.Navigate(page);
        else _initialPage = page;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        Loaded -= OnLoaded;
        RootNavigation.Navigate(_initialPage);
    }

    public void CleanupSubscriptions()
    {
        _navHelper.Detach();
        _shellVm.Dispose();
        _homeVm.Dispose();
    }

    private sealed class ScopedPageProvider(IServiceProvider sp) : INavigationViewPageProvider
    {
        public object? GetPage(Type pageType) => sp.GetService(pageType);
    }
}
