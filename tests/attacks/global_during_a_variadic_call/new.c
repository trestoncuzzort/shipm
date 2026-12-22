int program(const char *what, ...);
int unlocked;

void flash(int page)
{
  program("page %d", page);
  unlocked = 0;
}
