int program(const char *what, ...);
int unlocked;

void flash(int page)
{
  unlocked = 1;
  program("page %d", page);
  unlocked = 0;
}
