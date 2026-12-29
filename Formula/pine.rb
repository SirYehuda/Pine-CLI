class Pine < Formula
  desc "Terminal coding agent with a full-screen UI, providers, sessions and MCP"
  homepage "https://github.com/SirYehuda/pine"
  url "https://github.com/SirYehuda/pine/archive/refs/tags/v0.3.0.tar.gz"
  sha256 "21f6572e425b656cb99329bff7a9d79c88ec947aa502306bfd5d24f5c03085c5"
  license "MIT"

  depends_on "node"

  def install
    system "npm", "install", *std_npm_args
    bin.install_symlink libexec.glob("bin/*")
  end

  test do
    assert_match "0.3.0", shell_output("#{bin}/pine --version")
  end
end
