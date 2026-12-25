cask "memoire" do
  arch arm: "aarch64", intel: "x64"

  version "@VERSION@"
  sha256 arm:   "@SHA256_DMG_ARM@",
         intel: "@SHA256_DMG_INTEL@"

  url "https://github.com/Riley1101/memoire/releases/download/app-v#{version}/memoire_#{version}_#{arch}.dmg"
  name "Memoire"
  desc "Writing app for long-form fiction"
  homepage "https://memoirewriter.app/"

  livecheck do
    url :url
    regex(/^app-v(\d+(?:\.\d+)+)$/i)
    strategy :github_latest
  end

  auto_updates true
  depends_on :macos

  app "memoire.app"

  caveats <<~EOS
    Memoire isn't notarized yet, so macOS blocks it the first time. Open it once,
    then choose System Settings > Privacy & Security > Open Anyway.
  EOS
end
