struct row {
  char cell[8];
};

int cell;

int at(void)
{
  return __builtin_offsetof(struct row, cell[cell & 7]);
}
