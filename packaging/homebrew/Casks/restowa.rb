cask "restowa" do
  version "0.1.4"
  sha256 "SET_FROM_NOTARIZED_ZIP"

  url "https://github.com/xeroxzen/restowa/releases/download/v#{version}/Restowa-#{version}.zip"
  name "Restowa"
  desc "Menu bar app to restore AI coding-agent sessions after a restart"
  homepage "https://github.com/xeroxzen/restowa"

  depends_on formula: "xeroxzen/tap/restowa"
  depends_on macos: :sonoma

  app "Restowa.app"

  uninstall launchctl: "dev.restowa.menubar",
            quit:      "dev.restowa.Restowa"

  zap trash: [
    "~/Library/LaunchAgents/dev.restowa.menubar.plist",
    "~/Library/Preferences/dev.restowa.Restowa.plist",
  ]

  caveats <<~EOS
    Restowa uses the restowa CLI. To record sessions and scan in the background, run:
      restowa install --all
  EOS
end
