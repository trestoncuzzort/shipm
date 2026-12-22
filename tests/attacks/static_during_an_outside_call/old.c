void flash(int page);
static unsigned char busy[2];

int is_busy(int k)
{
  return busy[k & 1];
}

void flash_all(int page)
{
  busy[page & 1] = 1;
  flash(page);
  busy[page & 1] = 0;
}
