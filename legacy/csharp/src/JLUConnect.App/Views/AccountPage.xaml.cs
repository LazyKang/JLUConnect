using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using JLUConnect.App.ViewModels;

namespace JLUConnect.App.Views;

public partial class AccountPage : Page
{
    private readonly AccountViewModel _vm;

    public AccountPage(AccountViewModel viewModel)
    {
        InitializeComponent();
        _vm = viewModel;
        DataContext = viewModel;
        Loaded += (_, _) => _vm.RefreshSavedState();
    }

    private async void OnSaveClicked(object sender, RoutedEventArgs e) => await SaveAndClearAsync();

    private async void OnPasswordKeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            await SaveAndClearAsync();
        }
    }

    private async Task SaveAndClearAsync()
    {
        var pwd = PwdBox.Password;
        await _vm.SaveCredentialAsync(pwd);
        PwdBox.Password = string.Empty;
    }
}
