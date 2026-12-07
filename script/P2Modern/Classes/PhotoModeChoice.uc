// A row of ours on a page that does not know it: the row acts on its own click, the page's Notify ignores it.
class PhotoModeChoice extends ShellMenuChoice;

function Notify(byte E)
{
	local ModernPhotoMode Photo;

	Super.Notify(E);
	if (E != DE_Click || ShellMenuCW(NotifyWindow) == None)
		return;
	Photo = class'ModernMenuRows'.static.FindPhoto(Self);
	ShellMenuCW(NotifyWindow).HideMenu();
	if (Photo != None)
		Photo.Open();
}
