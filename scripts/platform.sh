# What is different on Windows and Linux, for the other scripts.
case "$(uname -s)" in
  Linux) platform=linux program_file=offleash ;;
  MINGW* | MSYS*) platform=windows program_file=offleash.exe ;;
  *) echo "Offleash runs on Windows and Linux only." >&2; exit 1 ;;
esac
