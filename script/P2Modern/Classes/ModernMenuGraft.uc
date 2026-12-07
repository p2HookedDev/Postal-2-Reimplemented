// The host routes retail's ShellMenuCW.AddHelpItem here, so our rows join every page built on the retail ones.
class ModernMenuGraft extends BaseMenuBig;

function ShellWrappedTextControl AddHelpItem()
{
	class'ModernMenuRows'.static.AddRows(Self);
	return Super.AddHelpItem();
}
