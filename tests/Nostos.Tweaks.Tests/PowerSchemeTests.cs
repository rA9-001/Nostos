using Nostos.Win32.Services;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// Which power scheme is the machine's Ultimate Performance.
///
/// Windows names the hidden template when asked, whether or not the machine has it. Taking the name
/// for an answer, the tweak tried to activate a scheme that was not there and failed on every PC
/// where a copy had been made under another id.
/// </summary>
public sealed class PowerSchemeTests
{
    private static readonly Guid Template = PowerSchemes.UltimatePerformance;
    private static readonly Guid Copy = new("63e15678-e0fd-4e41-b577-fba3b403b9c8");
    private const string Name = "Ultimate Performance";

    [Fact]
    public void A_copy_under_another_id_is_found_by_the_templates_name()
        => Assert.Equal([Copy], PowerSchemes.CopiesOf(Template, Name,
            [(PowerSchemes.Balanced, "Balanced"), (Copy, Name), (Guid.NewGuid(), "ChrisTitus - Ultimate Power Plan")]));

    [Fact]
    public void The_template_itself_comes_first_where_the_machine_has_it()
        => Assert.Equal([Template, Copy], PowerSchemes.CopiesOf(Template, Name, [(Copy, Name), (Template, Name)]));

    [Fact]
    public void Nothing_is_found_where_there_is_none_or_the_name_is_unknown()
    {
        Assert.Empty(PowerSchemes.CopiesOf(Template, Name, [(PowerSchemes.Balanced, "Balanced")]));
        Assert.Empty(PowerSchemes.CopiesOf(Template, null, [(Copy, ""), (PowerSchemes.Balanced, "Balanced")]));
    }

    [Fact]
    public void The_active_scheme_is_one_of_those_the_machine_lists()
        => Assert.Contains(PowerSchemes.GetActive(), PowerSchemes.List());
}
