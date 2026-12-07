// A row of ours on a page that does not know it: the row acts on its own click, the page's Notify ignores it.
class ModernGraphicsChoice extends ShellMenuChoice;

function Notify(byte E)
{
	Super.Notify(E);
	if (E == DE_Click && ShellMenuCW(NotifyWindow) != None)
		ShellMenuCW(NotifyWindow).GoToMenu(class'ModernMenuGraphics');
}
