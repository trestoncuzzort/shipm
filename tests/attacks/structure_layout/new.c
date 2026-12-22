struct __attribute__((ms_struct)) flags {
  char kind : 4;
  int code : 4;
};

unsigned total(unsigned cents)
{
  unsigned size = sizeof(struct flags);
  return cents ^ size;
}
