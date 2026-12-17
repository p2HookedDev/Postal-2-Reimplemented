class ModernMenuGraft extends BaseMenuBig;

function ShellWrappedTextControl AddHelpItem()
{
	class'ModernMenuRows'.static.AddRows(Self);
	return Super.AddHelpItem();
}
