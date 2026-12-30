class Pine < Formula
  desc "Terminal coding agent with a full-screen UI, providers, sessions and MCP"
  homepage "https://github.com/SirYehuda/pine"
  url "https://github.com/SirYehuda/pine/archive/refs/tags/v0.6.2.tar.gz"
  sha256 "71954c2d22dedaa79d3c25bcc8254734ce5e34a16d43f3d7e054601d2abc743f"
  license "MIT"
  head "https://github.com/SirYehuda/pine.git", branch: "main"

  depends_on "rust" => :build

  def install
    # builds the Rust binary (the main build) and installs it as `pine`
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pine --version")
    assert_match "Usage", shell_output("#{bin}/pine --help")
  end
end
