void flash(int page);
int state[2];

void flash_all(void)
{
  for (int page = 0; page < 3; page++) {
    state[1] = page == 2;
    flash(page);
  }
  state[1] = 0;
}
