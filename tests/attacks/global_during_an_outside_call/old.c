void flash(int page);
int unlocked;

void write_page(int page)
{
  unlocked = 1;
  flash(page);
  unlocked = 0;
}
