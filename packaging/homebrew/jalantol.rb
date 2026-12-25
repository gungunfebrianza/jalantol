cask "jalantol" do
  version "0.8.6"
  sha256 "202770dd0bc447ec9d95b840627ee0f70b0f432b84d761154fe516e45df2a36c"

  url "https://github.com/gungunfebrianza/jalantol/releases/download/v#{version}/Jalantol-#{version}-macos-universal.tar.gz"
  name "Jalantol"
  desc "Private folder sharing, two-way sync and Google Drive backups over Tailscale"
  homepage "https://github.com/gungunfebrianza/jalantol"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "Jalantol-#{version}-macos-universal/Jalantol.app"
  binary "#{appdir}/Jalantol.app/Contents/MacOS/jalantol"

  uninstall quit: "com.jalantol.desktop"

  zap trash: [
    "~/Library/Application Support/.jalantol",
    "~/Library/Application Support/jalantol",
    "~/Library/LaunchAgents/org.jalantol.*.plist",
  ]
end
