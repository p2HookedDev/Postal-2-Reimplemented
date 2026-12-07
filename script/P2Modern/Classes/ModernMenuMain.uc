// Runs on retail's page object, so it may call only functions retail's MenuMain has.
class ModernMenuMain extends MenuMain;

function AddSocialIcons()
{
	local Texture BannerTexture;
	local ShellBitmapSocial Banner;

	Super.AddSocialIcons();

	if (!PlatformIsWindows() || Root.WinWidth == 0 || Root.WinHeight == 0)
		return;

	if (!GetLevel().SteamOwnsGame(P4_GAME_APPID))
		BannerTexture = Postal4Texture;
	else if (!GetLevel().SteamOwnsDLC(PL_DLC_APPID))
		BannerTexture = ParadiseLostTexture;
	else
		return;

	Banner = ShellBitmapSocial(Root.CreateWindow(class'ShellBitmapSocial', Root.WinWidth * 0.02, Root.WinHeight * 0.92 - 255, 300, 235));
	Banner.bStretch = true;
	Banner.bCenter = true;
	Banner.T = BannerTexture;
	Banner.R.W = BannerTexture.USize;
	Banner.R.H = BannerTexture.VSize;
	Banner.MyMenu = Self;

	if (BannerTexture == Postal4Texture)
		Postal4Icon = Banner;
	else
		ParadiseLostIcon = Banner;
}
