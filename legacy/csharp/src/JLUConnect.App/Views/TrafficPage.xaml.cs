using System.Windows.Controls;
using JLUConnect.App.ViewModels;

namespace JLUConnect.App.Views;

public partial class TrafficPage : Page
{
    public TrafficPage(TrafficViewModel viewModel)
    {
        InitializeComponent();
        DataContext = viewModel;
    }
}
