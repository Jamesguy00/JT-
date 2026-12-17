# Homebrew formula for the JT- interpreter.
#
# Tap this repository, then install:
#
#   brew tap Jamesguy00/JT- https://github.com/Jamesguy00/JT-
#   brew install jtminus
#
# The sha256 lines are placeholders until a release exists. The release
# workflow rewrites them from SHA256SUMS. To fill them by hand:
#
#   sh scripts/fill-checksums.sh SHA256SUMS 0.1.0

class Jtminus < Formula
  desc "JT- programming language"
  homepage "https://github.com/Jamesguy00/JT-"
  version "0.1.0"

  on_macos do
    on_arm do
      url "https://github.com/Jamesguy00/JT-/releases/download/v#{version}/jtminus-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_intel do
      url "https://github.com/Jamesguy00/JT-/releases/download/v#{version}/jtminus-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Jamesguy00/JT-/releases/download/v#{version}/jtminus-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_intel do
      url "https://github.com/Jamesguy00/JT-/releases/download/v#{version}/jtminus-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  def install
    bin.install "jtminus"
  end

  test do
    (testpath/"hello.jtm").write("print(\"hello\");\n")
    assert_equal "hello\n", shell_output("#{bin}/jtminus run hello.jtm")
  end
end
