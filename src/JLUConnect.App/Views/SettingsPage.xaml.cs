using System.Windows.Controls;
using JLUConnect.App.ViewModels;

namespace JLUConnect.App.Views;

public partial class SettingsPage : Page
{
    public SettingsPage(SettingsViewModel viewModel)
    {
        InitializeComponent();
        DataContext = viewModel;
    }
}
