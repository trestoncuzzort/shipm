int role(int id, const char **name)
{
  *name = id == 1 ? "guest" : "user";
  return 0;
}
