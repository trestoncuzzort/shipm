int send_line(char *line);

int tell(void)
{
  char line[4] = "no!";
  return send_line(line);
}
