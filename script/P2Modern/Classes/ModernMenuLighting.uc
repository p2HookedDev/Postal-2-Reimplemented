class ModernMenuLighting extends ModernMenuPage;

const QualityKey = "ModernShadowQuality";

var localized string    SoftnessNames[3];
var localized string    IndirectNames[3];

// An ini from before the one quality row shows the higher of its old sun and lamp shadow levels.
function int ReadLevel(string Key, int High)
{
	if (Key == QualityKey && ReadKey(QualityKey) == "")
		return Max(Super.ReadLevel("ModernSunShadows", High), Super.ReadLevel("ModernLampShadows", High));
	return Super.ReadLevel(Key, High);
}

function CreateMenuContents()
{
	local UWindowComboControl Combo;
	local int i;

	Super.CreateMenuContents();

	AddTitle(TitleText, TitleFont, TitleAlign);

	bUpdate = false;
	Combo = AddLevelCombo(0, QualityKey, 3, 4);
	AddNames(Combo, 0, 4);
	AddLevelSlider(1, "ModernShadowDistance", 1, 5, 4);
	Combo = AddLevelCombo(2, "ModernShadowSoftness", 0, 2);
	for (i = 0; i < ArrayCount(SoftnessNames); i++)
		Combo.AddItem(SoftnessNames[i]);
	Combo = AddLevelCombo(3, "ModernContactShadows", 1, 2);
	AddNames(Combo, 0, 1);
	Combo.AddItem(LevelNames[3]);
	Combo = AddLevelCombo(4, "ModernAO", 2, 3);
	AddNames(Combo, 0, 3);
	Combo = AddLevelCombo(5, "ModernIndirect", 1, 2);
	for (i = 0; i < ArrayCount(IndirectNames); i++)
		Combo.AddItem(IndirectNames[i]);
	AddBack();
	LoadRows();
}

function RowChanged(int i)
{
	if (RowKeys[i] != "ModernShadowSoftness")
		Super.RowChanged(i);
}

defaultproperties
{
	TitleText="Shadows and Lighting"
	BackHelp="Return to the Modern Graphics menu."

	SoftnessNames(0)="Sharp"
	SoftnessNames(1)="Realistic"
	SoftnessNames(2)="Softer"

	IndirectNames(0)="Off"
	IndirectNames(1)="Sky"
	IndirectNames(2)="Sky and bounce"

	Labels(0)="Shadow quality"
	Labels(1)="Shadow distance"
	Labels(2)="Shadow softness"
	Labels(3)="Contact shadows"
	Labels(4)="Ambient occlusion"
	Labels(5)="Indirect lighting"

	Helps(0)="Shadows from the sun and every lamp. Each step up is sharper near you; High and Ultra use about 1 GB of video memory."
	Helps(1)="How far away sun shadows reach. Farther adds coarser steps further out; the detail near you stays the same."
	Helps(2)="How soft shadow edges are. Sharp keeps every edge crisp; Realistic follows the size of each lamp and the sun; Softer doubles it."
	Helps(3)="Small shadows where objects touch the ground and walls, from the sun and lamps."
	Helps(4)="Darkens corners, creases and gaps. Medium and High also dim sky light under roofs and overhangs."
	Helps(5)="Lights shaded areas with the colours of the sky. Sky and bounce adds light bouncing off nearby surfaces."
}
