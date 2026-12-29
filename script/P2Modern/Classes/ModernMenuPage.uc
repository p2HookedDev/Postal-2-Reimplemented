class ModernMenuPage extends ShellMenuCW;

const KeyPath = "ini:Engine.Engine.RenderDevice";
const MasterKey = "ModernGraphics";
const PresetKey = "ModernPreset";
const CustomPreset = 4;

var UWindowDialogControl    Rows[10];
var string                  RowKeys[10];
var int                     RowHigh[10];
var int                     RowTop[10];
var int                     RowCount;

var localized string        Labels[10];
var localized string        Helps[10];
var localized string        LevelNames[5];
var localized string        TitleText;
var localized string        BackHelp;
var Color                   DimTextColor;
var bool                    bUpdate;
var localized string        PhotoScaleNames[5];
var localized string        PhotoOutputNames[2];
var localized string        PhotoScaleLabel, PhotoScaleHelp;
var localized string        PhotoOutputLabel, PhotoOutputHelp;

function string ReadKey(string Key)
{
	return GetPlayerOwner().ConsoleCommand("get" @ KeyPath @ Key);
}

function WriteKey(string Key, string Value)
{
	GetPlayerOwner().ConsoleCommand("set" @ KeyPath @ Key @ Value);
}

function bool MasterOn()
{
	local string Value;

	Value = ReadKey(MasterKey);
	return Value ~= "True" || Value == "1";
}

function int ReadLevel(string Key, int High)
{
	local string Value;
	local int i;

	Value = ReadKey(Key);
	if (Key == "ModernPhotoScale")
	{
		for (i = 0; i < ArrayCount(PhotoScaleNames); i++)
			if (Value == string(i))
				return i;
		return High;
	}
	if (Value == "")
		return High;
	if (Value ~= "True")
		return Max(High, 1);
	if (Value ~= "False")
		return 0;
	return int(Value);
}

function AddRow(UWindowDialogControl C, string Key, int High, int Top)
{
	Rows[RowCount] = C;
	RowKeys[RowCount] = Key;
	RowHigh[RowCount] = High;
	RowTop[RowCount] = Top;
	RowCount++;
}

function UWindowComboControl AddLevelCombo(int Row, string Key, int High, int Top)
{
	local UWindowComboControl Combo;

	Combo = AddComboBox(Labels[Row], Helps[Row], ItemFont);
	AddRow(Combo, Key, High, Top);
	return Combo;
}

function AddNames(UWindowComboControl Combo, int First, int Last)
{
	local int i;

	for (i = First; i <= Last; i++)
		Combo.AddItem(LevelNames[i]);
}

// Both the options page and Photo Mode use the same persistent choices.
function AddPhotoOutputRows()
{
	local UWindowComboControl Combo;
	local int i;

	Combo = AddComboBox(PhotoScaleLabel, PhotoScaleHelp, ItemFont);
	AddRow(Combo, "ModernPhotoScale", 0, ArrayCount(PhotoScaleNames) - 1);
	for (i = 0; i < ArrayCount(PhotoScaleNames); i++)
		Combo.AddItem(PhotoScaleNames[i]);

	Combo = AddComboBox(PhotoOutputLabel, PhotoOutputHelp, ItemFont);
	AddRow(Combo, "ModernPhotoFullSize", 0, ArrayCount(PhotoOutputNames) - 1);
	for (i = 0; i < ArrayCount(PhotoOutputNames); i++)
		Combo.AddItem(PhotoOutputNames[i]);
}

function AddLevelSlider(int Row, string Key, int Low, int Top, int High)
{
	AddRow(AddSlider(Labels[Row], Helps[Row], ItemFont, Low, Top), Key, High, Top);
}

function AddBox(int Row, string Key)
{
	AddRow(AddCheckbox(Labels[Row], Helps[Row], ItemFont), Key, 1, 1);
}

function AddBack()
{
	BackChoice = AddChoice(BackText, BackHelp, ItemFont, ItemAlign, true);
}

function ShowRow(UWindowDialogControl C, bool bOn)
{
	local UWindowComboControl Combo;

	if (bOn)
		C.SetTextColor(ShellLookAndFeel(LookAndFeel).NormalTextColor);
	else
		C.SetTextColor(DimTextColor);
	if (UWindowCheckbox(C) != None)
		UWindowCheckbox(C).bDisabled = !bOn;
	Combo = UWindowComboControl(C);
	if (Combo != None && Combo.Button != None)
		Combo.Button.bDisabled = !bOn;
	if (Combo != None && Combo.LeftButton != None)
		Combo.LeftButton.bDisabled = !bOn;
	if (Combo != None && Combo.RightButton != None)
		Combo.RightButton.bDisabled = !bOn;
}

function LoadRows()
{
	local int i;
	local int Level;
	local bool bOn;

	bUpdate = false;
	bOn = MasterOn();
	for (i = 0; i < RowCount; i++)
	{
		Level = Clamp(ReadLevel(RowKeys[i], RowHigh[i]), 0, RowTop[i]);
		if (UWindowCheckbox(Rows[i]) != None)
			UWindowCheckbox(Rows[i]).SetValue(Level > 0);
		else if (UWindowComboControl(Rows[i]) != None)
			UWindowComboControl(Rows[i]).SetSelectedIndex(Level);
		else if (UWindowHSliderControl(Rows[i]) != None)
			UWindowHSliderControl(Rows[i]).SetValue(Level, true);
		ShowRow(Rows[i], bOn);
	}
	bUpdate = true;
}

function WriteRow(int i)
{
	if (UWindowCheckbox(Rows[i]) != None)
		WriteKey(RowKeys[i], string(UWindowCheckbox(Rows[i]).bChecked));
	else if (UWindowComboControl(Rows[i]) != None)
		WriteKey(RowKeys[i], string(UWindowComboControl(Rows[i]).GetSelectedIndex()));
	else if (UWindowHSliderControl(Rows[i]) != None)
		WriteKey(RowKeys[i], string(int(UWindowHSliderControl(Rows[i]).GetValue())));
}

function RowChanged(int i)
{
	if (RowKeys[i] != "ModernPhotoScale" && RowKeys[i] != "ModernPhotoFullSize")
		WriteKey(PresetKey, string(CustomPreset));
}

function Notify(UWindowDialogControl C, byte E)
{
	local int i;

	Super.Notify(C, E);

	if (C == None)
		return;
	if (E == DE_Click && C == BackChoice)
	{
		GoBack();
		return;
	}
	if (E != DE_Change || !bUpdate)
		return;
	for (i = 0; i < RowCount; i++)
		if (C == Rows[i])
		{
			if (!MasterOn())
			{
				LoadRows();
				return;
			}
			WriteRow(i);
			RowChanged(i);
			return;
		}
}

defaultproperties
{
	LevelNames(0)="Off"
	LevelNames(1)="Low"
	LevelNames(2)="Medium"
	LevelNames(3)="High"
	LevelNames(4)="Ultra"

	PhotoScaleLabel="Photo render scale"
	PhotoScaleHelp="Changes 3D resolution in Photo Mode only. Very large sizes fall back to native."
	PhotoScaleNames(0)="Game scale"
	PhotoScaleNames(1)="100% (Native)"
	PhotoScaleNames(2)="125%"
	PhotoScaleNames(3)="150%"
	PhotoScaleNames(4)="200%"

	PhotoOutputLabel="Photo output"
	PhotoOutputHelp="Above 100%, Full-size world saves the larger image without the HUD or bars."
	PhotoOutputNames(0)="Screen"
	PhotoOutputNames(1)="Full-size world"

	DimTextColor=(R=110,G=110,B=110,A=255)

	MenuWidth=600.000000
	ItemHeight=26.000000
	ItemSpacingY=2.000000
	HintLines=3
}
