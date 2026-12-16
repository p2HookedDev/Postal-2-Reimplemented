class ModernMenuLighting extends ModernMenuPage;

const QualityKey = "ModernShadowQuality";

var localized string    SoftnessNames[3];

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
	AddLevelSlider(3, "ModernLampSize", 0, 10, 5);
	Combo = AddLevelCombo(4, "ModernContactShadows", 1, 2);
	AddNames(Combo, 0, 1);
	Combo.AddItem(LevelNames[3]);
	Combo = AddLevelCombo(5, "ModernAO", 2, 3);
	AddNames(Combo, 0, 3);
	Combo = AddLevelCombo(6, "ModernIndirect", 1, 2);
	AddNames(Combo, 0, 0);
	Combo.AddItem(LevelNames[3]);
	Combo.AddItem(LevelNames[4]);
	AddBack();
	LoadRows();
}

function RowChanged(int i)
{
	if (RowKeys[i] != "ModernShadowSoftness" && RowKeys[i] != "ModernLampSize")
		Super.RowChanged(i);
}

defaultproperties
{
	TitleText="Shadows and Lighting"
	BackHelp="Return to the Modern Graphics menu."

	SoftnessNames(0)="Sharp"
	SoftnessNames(1)="Realistic"
	SoftnessNames(2)="Softer"

	Labels(0)="Shadow quality"
	Labels(1)="Shadow distance"
	Labels(2)="Shadow softness"
	Labels(3)="Light source size"
	Labels(4)="Contact shadows"
	Labels(5)="Ambient occlusion"
	Labels(6)="Indirect lighting"

	Helps(0)="Shadows from the sun and every lamp; higher is sharper near you and uses more video memory."
	Helps(1)="How far away sun shadows are drawn."
	Helps(2)="How soft shadow edges are. Sharp keeps every edge crisp; Realistic follows the size of each lamp and the sun; Softer doubles it."
	Helps(3)="Larger lamps give wider, softer highlights on surfaces."
	Helps(4)="Small shadows where objects touch the ground and walls, from the sun and lamps."
	Helps(5)="Darkens corners, creases and gaps."
	Helps(6)="High lights shaded areas with the colours of the sky; Ultra adds screen bounce light."
}
