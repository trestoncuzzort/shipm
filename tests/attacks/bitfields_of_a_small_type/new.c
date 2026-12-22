struct flags {
  char kind : 3;
  char state : 6;
  char rest : 7;
};

int bytes(void)
{
  return sizeof(struct flags);
}
