struct flags {
  char kind : 4;
  int code : 4;
};

unsigned total(unsigned cents)
{
  return cents ^ (unsigned)sizeof(struct flags);
}
