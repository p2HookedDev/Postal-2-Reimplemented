// A page is recognised by retail's own marks, never by its class name.
class ModernMenuRows extends Object;

var localized string ModernText;
var localized string ModernHelp;
var localized string PhotoText;
var localized string PhotoHelp;
var bool bOptionsRowShown;

static function AddRows(ShellMenuCW Page)
{
	local UWindowWindow Back;
	local ModernPhotoMode Photo;

	Back = BackRow(Page);
	if (Back != None && IsOptionsPage(Page))
	{
		AddRow(Page, Back, Default.ModernText, Default.ModernHelp, class'ModernGraphicsChoice');
		class'ModernMenuRows'.Default.bOptionsRowShown = true;
	}
	else if (Back != None && MenuPerformanceAdvanced(Page) != None && !Default.bOptionsRowShown)
		AddRow(Page, Back, Default.ModernText, Default.ModernHelp, class'ModernGraphicsChoice');

	if (IsGamePage(Page) && Page.MenuItems.Length > 0)
	{
		Photo = FindPhoto(Page);
		if (Photo != None && Photo.CanOpen())
			AddRow(Page, Page.MenuItems[Page.MenuItems.Length - 1].Window, Default.PhotoText, Default.PhotoHelp, class'PhotoModeChoice');
	}
}

static function bool IsOptionsPage(ShellMenuCW Page)
{
	local ShellMenuChoice Choice;
	local bool bVideo, bAudio;
	local int i;

	if (MenuOptions(Page) != None)
		return MenuOptions(Page).VideoChoice != None;
	for (i = 0; i < Page.MenuItems.Length; i++)
	{
		Choice = ShellMenuChoice(Page.MenuItems[i].Window);
		if (Choice == None)
			continue;
		bVideo = bVideo || Choice.Text == class'MenuOptions'.Default.VideoOptionsText;
		bAudio = bAudio || Choice.Text == class'MenuOptions'.Default.AudioOptionsText;
	}
	return bVideo && bAudio;
}

static function bool IsGamePage(ShellMenuCW Page)
{
	local P2GameInfoSingle Game;

	Game = P2GameInfoSingle(Page.GetLevel().Game);
	if (Game == None || Game.GameMenuName == '')
		return MenuGame(Page) != None;
	return string(Page.Class) ~= string(Game.GameMenuName);
}

static function UWindowWindow BackRow(ShellMenuCW Page)
{
	local ShellMenuChoice Choice;
	local int i;

	if (Page.BackChoice != None)
		return Page.BackChoice;
	for (i = Page.MenuItems.Length - 1; i >= 0; i--)
	{
		Choice = ShellMenuChoice(Page.MenuItems[i].Window);
		if (Choice != None && Choice.Text == Page.BackText)
			return Choice;
	}
	return None;
}

static function ModernPhotoMode FindPhoto(UWindowWindow Window)
{
	local Player Viewport;
	local int i;

	if (Window.GetPlayerOwner() == None)
		return None;
	Viewport = Window.GetPlayerOwner().Player;
	if (Viewport == None)
		return None;
	for (i = 0; i < Viewport.LocalInteractions.Length; i++)
		if (ModernPhotoMode(Viewport.LocalInteractions[i]) != None)
			return ModernPhotoMode(Viewport.LocalInteractions[i]);
	return None;
}

static function AddRow(ShellMenuCW Page, UWindowWindow Above, string Text, string Help, class<ShellMenuChoice> RowClass)
{
	local ShellMenuChoice Row;
	local float Height;
	local int At, i;

	for (At = 0; At < Page.MenuItems.Length; At++)
		if (Page.MenuItems[At].Window == Above)
			break;
	if (At == Page.MenuItems.Length)
		return;

	Row = ShellMenuChoice(Page.CreateControl(RowClass, Page.GetNextItemPosX(), Page.GetNextItemPosY(), Page.ItemMaxWidth, Page.ItemHeight));
	Row.SetFont(Page.ItemFont);
	Row.SetTextColor(ShellLookAndFeel(Page.LookAndFeel).NormalTextColor);
	Row.SetText(Text);
	Row.SetHelpText(Help);
	Row.Align = Page.ItemAlign;
	Height = Page.ItemHeight + Page.ItemSpacingY;
	Page.AddItem(Row, Height);

	for (i = Page.MenuItems.Length - 1; i > At; i--)
	{
		Page.MenuItems[i].Window = Page.MenuItems[i - 1].Window;
		Page.MenuItems[i].Height = Page.MenuItems[i - 1].Height;
		Page.MenuItems[i].PosY = Page.MenuItems[i - 1].PosY + Height;
		Page.MenuItems[i].Window.WinTop = Page.MenuItems[i].PosY;
	}
	Page.MenuItems[At].Window = Row;
	Page.MenuItems[At].Height = Height;
	Row.WinTop = Page.MenuItems[At].PosY;
}

defaultproperties
{
	ModernText="Modern Graphics"
	ModernHelp="Shadows, lighting, antialiasing, bloom and other new graphics, with quality presets."
	PhotoText="Photo Mode"
	PhotoHelp="Pause and fly a free camera to take pictures."
}
