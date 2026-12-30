using JLUConnect.Core.Auth;
using JLUConnect.Core.Interfaces;
using JLUConnect.Core.Models;

namespace JLUConnect.Infrastructure.Auth;

/// <summary>
/// Dynamically delegates authentication to the real JLU Dr.COM UDP provider or the local Mock provider
/// based on <see cref="AppSettings.AuthMode"/>.
/// </summary>
public sealed class DelegatingAuthProvider : IAuthenticationProvider
{
    private readonly ISettingsStore _settingsStore;
    private readonly JluDrcomAuthProvider _realProvider;
    private readonly MockAuthProvider _mockProvider;

    public DelegatingAuthProvider(
        ISettingsStore settingsStore,
        JluDrcomAuthProvider realProvider,
        MockAuthProvider mockProvider)
    {
        _settingsStore = settingsStore;
        _realProvider = realProvider;
        _mockProvider = mockProvider;
    }

    public MockAuthProvider MockProvider => _mockProvider;

    private IAuthenticationProvider Active =>
        _settingsStore.Current.AuthMode == AuthProviderMode.Mock ? _mockProvider : _realProvider;

    public AuthProviderDescriptor Descriptor => Active.Descriptor;

    public Task<LoginResult> LoginAsync(LoginRequest request, CancellationToken ct) =>
        Active.LoginAsync(request, ct);

    public Task<AccountInfo?> GetAccountInfoAsync(CancellationToken ct) =>
        Active.GetAccountInfoAsync(ct);
}
