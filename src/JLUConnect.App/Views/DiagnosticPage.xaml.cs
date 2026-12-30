using System.Windows.Controls;
using JLUConnect.App.ViewModels;

namespace JLUConnect.App.Views;

public partial class DiagnosticPage : Page
{
    public DiagnosticPage(DiagnosticViewModel viewModel)
    {
        InitializeComponent();
        DataContext = viewModel;
    }
}
