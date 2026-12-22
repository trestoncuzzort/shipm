void flash(int page);
int unlocked;

void write_page(int page)
{
  flash(page);
  unlocked = 0;
}
