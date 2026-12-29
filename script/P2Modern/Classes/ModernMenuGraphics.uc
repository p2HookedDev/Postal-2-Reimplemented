class ModernMenuGraphics extends ModernMenuPage;

var UWindowCheckbox         MasterBox;
var UWindowComboControl     PresetCombo;
var ShellMenuChoice         LightingChoice;
var ShellMenuChoice         ImageChoice;
var ShellMenuChoice         EffectsChoice;
var ShellMenuChoice         SurfacesChoice;
var ShellMenuChoice         ParticlesChoice;
var ShellMenuChoice         ScreenChoice;
var ShellMenuChoice         MotionChoice;
var localized string        CustomName;

var string                  PresetKeys[10];
// Preset P sets PresetKeys[K] to PresetValues[P * 10 + K].
var int                     PresetValues[40];

function CreateMenuContents()
{
	Super.CreateMenuContents();

	AddTitle(TitleText, TitleFont, TitleAlign);

	bUpdate = false;
	MasterBox = AddCheckbox(Labels[0], Helps[0], ItemFont);
	PresetCombo = AddLevelCombo(1, "ModernPreset", 2, 4);
	AddNames(PresetCombo, 1, 4);
	PresetCombo.AddItem(CustomName);
	LightingChoice = AddChoice(Labels[2], Helps[2], ItemFont, ItemAlign);
	ImageChoice = AddChoice(Labels[3], Helps[3], ItemFont, ItemAlign);
	EffectsChoice = AddChoice(Labels[4], Helps[4], ItemFont, ItemAlign);
	SurfacesChoice = AddChoice(Labels[5], Helps[5], ItemFont, ItemAlign);
	ParticlesChoice = AddChoice(Labels[6], Helps[6], ItemFont, ItemAlign);
	ScreenChoice = AddChoice(Labels[7], Helps[7], ItemFont, ItemAlign);
	MotionChoice = AddChoice(Labels[8], Helps[8], ItemFont, ItemAlign);
	AddBack();
	LoadRows();
}

function LoadRows()
{
	bUpdate = false;
	MasterBox.SetValue(MasterOn());
	Super.LoadRows();
}

function RowChanged(int i)
{
	local int Preset;
	local int k;

	Preset = PresetCombo.GetSelectedIndex();
	if (Preset < 0 || Preset * ArrayCount(PresetKeys) >= ArrayCount(PresetValues))
		return;
	for (k = 0; k < ArrayCount(PresetKeys); k++)
		WriteKey(PresetKeys[k], string(PresetValues[Preset * ArrayCount(PresetKeys) + k]));
}

function Notify(UWindowDialogControl C, byte E)
{
	Super.Notify(C, E);

	if (C == None)
		return;
	if (E == DE_Click && C == LightingChoice)
		GoToMenu(class'ModernMenuLighting');
	else if (E == DE_Click && C == ImageChoice)
		GoToMenu(class'ModernMenuImage');
	else if (E == DE_Click && C == EffectsChoice)
		GoToMenu(class'ModernMenuEffects');
	else if (E == DE_Click && C == SurfacesChoice)
		GoToMenu(class'ModernMenuSurfaces');
	else if (E == DE_Click && C == ParticlesChoice)
		GoToMenu(class'ModernMenuParticles');
	else if (E == DE_Click && C == ScreenChoice)
		GoToMenu(class'ModernMenuScreen');
	else if (E == DE_Click && C == MotionChoice)
		GoToMenu(class'ModernMenuMotion');
	else if (E == DE_Change && bUpdate && C == MasterBox)
	{
		WriteKey("ModernGraphics", string(MasterBox.bChecked));
		LoadRows();
	}
}

defaultproperties
{
	TitleText="Modern Graphics"
	BackHelp="Return to the Options menu."
	CustomName="Custom"

	Labels(0)="Modern graphics"
	Labels(1)="Quality preset"
	Labels(2)="Shadows and lighting"
	Labels(3)="Image quality"
	Labels(4)="Post processing"
	Labels(5)="Surfaces and reflections"
	Labels(6)="Blood and particles"
	Labels(7)="Screen and HUD"
	Labels(8)="Animation"

	Helps(0)="Turns every new graphics feature on or off; off is the original look."
	Helps(1)="Sets lighting and effects. Render scale, filtering, AA quality and photo choices stay as set."
	Helps(2)="Shadow quality, distance and softness, light source size, contact shadows, ambient occlusion and indirect lighting."
	Helps(3)="Antialiasing, bloom, sharpening, render scale, texture filtering and photo output."
	Helps(4)="God rays, vignette, chromatic aberration and saturation."
	Helps(5)="Bump mapping, specular highlights, tessellation and screen space reflections."
	Helps(6)="Particle lighting, soft particles, drying blood, blood on bodies and puddles."
	Helps(7)="HUD scaling, widescreen FOV, centred HUD, Panini projection and draw distance fade."
	Helps(8)="Foot IK and hit reactions."

	PresetKeys(0)="ModernShadowQuality"
	PresetKeys(1)="ModernShadowDistance"
	PresetKeys(2)="ModernContactShadows"
	PresetKeys(3)="ModernAO"
	PresetKeys(4)="ModernIndirect"
	PresetKeys(5)="ModernAntiAliasing"
	PresetKeys(6)="ModernBloom"
	PresetKeys(7)="ModernSharpen"
	PresetKeys(8)="ModernTessellation"
	PresetKeys(9)="ModernTerrainDetail"

	PresetValues(0)=1
	PresetValues(1)=2
	PresetValues(2)=0
	PresetValues(3)=0
	PresetValues(4)=0
	PresetValues(5)=1
	PresetValues(6)=8
	PresetValues(7)=3
	PresetValues(8)=0
	PresetValues(9)=0

	PresetValues(10)=2
	PresetValues(11)=3
	PresetValues(12)=1
	PresetValues(13)=0
	PresetValues(14)=1
	PresetValues(15)=2
	PresetValues(16)=8
	PresetValues(17)=4
	PresetValues(18)=0
	PresetValues(19)=0

	PresetValues(20)=3
	PresetValues(21)=4
	PresetValues(22)=1
	PresetValues(23)=2
	PresetValues(24)=1
	PresetValues(25)=2
	PresetValues(26)=8
	PresetValues(27)=4
	PresetValues(28)=0
	PresetValues(29)=0

	PresetValues(30)=4
	PresetValues(31)=5
	PresetValues(32)=2
	PresetValues(33)=3
	PresetValues(34)=2
	PresetValues(35)=2
	PresetValues(36)=8
	PresetValues(37)=4
	PresetValues(38)=0
	PresetValues(39)=0
}
