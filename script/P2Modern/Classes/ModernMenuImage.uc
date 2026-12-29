class ModernMenuImage extends ModernMenuPage;

var localized string    SmoothingNames[3];
var localized string    ScaleNames[8];
var localized string    FilterNames[5];

function CreateMenuContents()
{
	local UWindowComboControl Combo;
	local int i;

	Super.CreateMenuContents();

	AddTitle(TitleText, TitleFont, TitleAlign);

	bUpdate = false;
	Combo = AddLevelCombo(0, "ModernAntiAliasing", 2, 2);
	for (i = 0; i < ArrayCount(SmoothingNames); i++)
		Combo.AddItem(SmoothingNames[i]);
	AddLevelSlider(1, "ModernBloom", 0, 10, 8);
	AddLevelSlider(2, "ModernSharpen", 0, 10, 4);
	Combo = AddLevelCombo(3, "ModernAAQuality", 2, 3);
	AddNames(Combo, 1, 4);
	Combo = AddLevelCombo(4, "ModernRenderScale", 4, 7);
	for (i = 0; i < ArrayCount(ScaleNames); i++)
		Combo.AddItem(ScaleNames[i]);
	Combo = AddLevelCombo(5, "ModernFiltering", 0, 4);
	for (i = 0; i < ArrayCount(FilterNames); i++)
		Combo.AddItem(FilterNames[i]);
	AddPhotoOutputRows();
	AddBack();
	LoadRows();
}

function int ReadLevel(string Key, int High)
{
	local string Value;
	local int i;

	if (Key != "ModernRenderScale")
		return Super.ReadLevel(Key, High);
	Value = ReadKey(Key);
	for (i = 0; i < ArrayCount(ScaleNames); i++)
		if (Value == string(i))
			return i;
	return High;
}

// The extra controls are display preferences and survive a preset change.
function RowChanged(int i)
{
	if (i < 3)
		Super.RowChanged(i);
}

defaultproperties
{
	TitleText="Image Quality"
	BackHelp="Return to the Modern Graphics menu."

	SmoothingNames(0)="Off"
	SmoothingNames(1)="FXAA"
	SmoothingNames(2)="SMAA"

	ScaleNames(0)="50%"
	ScaleNames(1)="67%"
	ScaleNames(2)="75%"
	ScaleNames(3)="85%"
	ScaleNames(4)="100% (Native)"
	ScaleNames(5)="125%"
	ScaleNames(6)="150%"
	ScaleNames(7)="200%"

	FilterNames(0)="Game settings"
	FilterNames(1)="Trilinear"
	FilterNames(2)="4x Anisotropic"
	FilterNames(3)="8x Anisotropic"
	FilterNames(4)="16x Anisotropic"

	Labels(0)="Antialiasing"
	Labels(1)="Bloom"
	Labels(2)="Sharpening"
	Labels(3)="Antialiasing quality"
	Labels(4)="World render scale"
	Labels(5)="Texture filtering"

	Helps(0)="Smooths jagged edges; FXAA is fastest, SMAA sharper."
	Helps(1)="A glow around bright lights."
	Helps(2)="Makes the picture crisper."
	Helps(3)="Adjusts FXAA edge sensitivity or SMAA search quality."
	Helps(4)="Lower for speed or raise for detail. The HUD stays sharp. Oversized requests use native resolution."
	Helps(5)="Keeps surfaces sharper when viewed at an angle."
}
