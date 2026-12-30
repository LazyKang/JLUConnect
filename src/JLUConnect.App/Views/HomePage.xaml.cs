using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using JLUConnect.App.ViewModels;

namespace JLUConnect.App.Views;

public partial class HomePage : Page
{
    private readonly HomeViewModel _vm;

    public HomePage(HomeViewModel viewModel)
    {
        InitializeComponent();
        _vm = viewModel;
        DataContext = viewModel;
        Loaded += (_, _) => _vm.RefreshCredentialState();
    }

    private async void OnInlineLoginClicked(object sender, RoutedEventArgs e) => await SubmitLoginAsync();

    private async void OnHomePasswordKeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            await SubmitLoginAsync();
        }
    }

    private async Task SubmitLoginAsync()
    {
        var pwd = HomePwdBox.Password;
        HomePwdBox.Password = string.Empty;
        await _vm.LoginFromHomeAsync(pwd);
    }
}
